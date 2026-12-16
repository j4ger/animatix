use super::helpers::*;

#[test]
fn candidate_prefix_breaks_on_unmatched_pop() {
    let path = Arc::new(scene_rect().to_path(0.1));
    let fill = Draw::Fill {
        path: Arc::clone(&path),
        rule: Fill::NonZero,
        transform: Affine::IDENTITY,
        brush: DrawBrush::Solid(Color::WHITE),
        brush_transform: None,
    };
    let pop = Draw::Pop;
    let push = Draw::Push {
        clip: path,
        fill: Fill::NonZero,
        transform: Affine::IDENTITY,
        blend: Some(screen()),
        alpha: 1.0,
    };
    assert_eq!(prefix_candidate_len(&[fill.clone(), pop, fill.clone()]), 1);
    assert_eq!(prefix_candidate_len(&[fill.clone(), push, fill.clone()]), 1);
}

#[test]
fn suffix_candidate_handles_balanced_unbalanced_and_backdrop_blend() {
    let path = Arc::new(scene_rect().to_path(0.1));
    let fill = solid_rect_draw(Rect::new(0.0, 0.0, 16.0, 16.0), Color::WHITE);
    let push_plain = Draw::Push {
        clip: Arc::clone(&path),
        fill: Fill::NonZero,
        transform: Affine::IDENTITY,
        blend: None,
        alpha: 1.0,
    };
    let push_screen = Draw::Push {
        clip: Arc::clone(&path),
        fill: Fill::NonZero,
        transform: Affine::IDENTITY,
        blend: Some(screen()),
        alpha: 1.0,
    };
    let pop = Draw::Pop;

    // Balanced plain Push/Pop group is included in suffix candidate.
    let balanced = [
        spatial_quad_draw(),
        push_plain.clone(),
        fill.clone(),
        pop.clone(),
    ];
    assert_eq!(suffix_candidate_len(&balanced, 1), 3);
    assert!(has_balanced_layer_stack(&balanced[..1]));

    // Backdrop-dependent blend mode stops the suffix scan before the group.
    let blended_end = [
        spatial_quad_draw(),
        push_screen.clone(),
        fill.clone(),
        pop.clone(),
    ];
    assert_eq!(suffix_candidate_len(&blended_end, 1), 0);

    // Plain draws after a backdrop-blended group are still eligible.
    let after_blend = [
        spatial_quad_draw(),
        push_screen,
        fill.clone(),
        pop.clone(),
        fill.clone(),
        fill.clone(),
    ];
    assert_eq!(suffix_candidate_len(&after_blend, 1), 2);
    assert!(has_balanced_layer_stack(&after_blend[..4]));

    // Unclosed outer Push before the suffix fails the prefix stack balance check.
    let unclosed_outer = [
        push_plain.clone(),
        spatial_quad_draw(),
        fill.clone(),
        fill.clone(),
    ];
    assert_eq!(suffix_candidate_len(&unclosed_outer, 1), 2);
    assert!(!has_balanced_layer_stack(&unclosed_outer[..2]));

    // Unmatched Pop inside the candidate stops before the Pop.
    let unmatched_pop = [spatial_quad_draw(), pop, fill.clone()];
    assert_eq!(suffix_candidate_len(&unmatched_pop, 1), 1);
    assert!(!has_balanced_layer_stack(&unmatched_pop[..2]));

    // Changing a draw inside a balanced Push/Pop group clamps common suffix to 0.
    let mut suffix = RetainedSuffix::default();
    let other_fill = solid_rect_draw(Rect::new(2.0, 2.0, 18.0, 18.0), Color::BLACK);
    let group_a = [push_plain.clone(), fill.clone(), fill.clone(), Draw::Pop];
    let group_b = [push_plain, other_fill, fill, Draw::Pop];
    assert_eq!(suffix.common(&group_a), 0);
    let raw_common = suffix.common(&group_b);
    assert_eq!(raw_common, 2, "only the trailing fill and pop matched");
    assert_eq!(
        balanced_suffix_len(&group_b, raw_common),
        0,
        "clamped suffix must not split a Push/Pop group"
    );
}

#[test]
fn suffix_candidate_respects_draw_and_element_budgets() {
    let fill = solid_rect_draw(Rect::new(0.0, 0.0, 8.0, 8.0), Color::WHITE);
    let mut many = vec![spatial_quad_draw()];
    many.extend(std::iter::repeat_n(fill, MAX_RETAINED_DRAWS + 16));
    assert_eq!(suffix_candidate_len(&many, 1), MAX_RETAINED_DRAWS);

    let huge = complex_path_draw(MAX_RETAINED_ELEMENTS + 10, Color::WHITE);
    let over_budget = [
        spatial_quad_draw(),
        huge,
        solid_rect_draw(Rect::new(0.0, 0.0, 8.0, 8.0), Color::WHITE),
    ];
    assert_eq!(suffix_candidate_len(&over_budget, 1), 1);
}

#[test]
fn retained_suffix_caches_balanced_push_pop_overlay_after_spatial_and_matches_direct_raster() {
    let Some((device, queue)) =
        pollster::block_on(crate::test_support::create_headless_device("retained suffix spatial"))
    else {
        crate::testing::skip_if_no_gpu();
        return;
    };
    let mut frame = FrameGpu::new(&device, &queue);
    let mut reference = RasterGpu::new(&device, &queue);
    let dst = target(&device, WIDTH, HEIGHT);
    let expected = target(&device, WIDTH, HEIGHT);
    let bg = solid_rect_draw(scene_rect(), Color::from_rgba8(18, 26, 40, 255));
    let hud = hud_overlay_draws(Color::from_rgba8(72, 196, 232, 255));

    for step in 0..3u32 {
        let mut draws = Vec::with_capacity(2 + hud.len());
        draws.push(bg.clone());
        draws.push(spatial_quad_draw());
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
            .expect("retained suffix spatial frame");
        queue.submit([encoder.finish()]);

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
            .expect("reference spatial frame");

        assert_eq!(
            frame.suffix.cached.as_ref().map(|cache| cache.len),
            if step == 0 { None } else { Some(hud.len()) },
            "spatial foreground suffix cache state on step {step}"
        );
        assert_eq!(
            readback_view(&device, &queue, &dst),
            readback_view(&device, &queue, &expected),
            "step {step} spatial suffix pixels must match direct rasterization"
        );
    }
}

#[test]
fn retained_suffix_caches_static_hud_after_animated_2d_middle_and_matches_direct_raster() {
    let Some((device, queue)) =
        pollster::block_on(crate::test_support::create_headless_device("retained suffix 2d"))
    else {
        crate::testing::skip_if_no_gpu();
        return;
    };
    let mut frame = FrameGpu::new(&device, &queue);
    let mut reference = RasterGpu::new(&device, &queue);
    let dst = target(&device, WIDTH, HEIGHT);
    let expected = target(&device, WIDTH, HEIGHT);
    let bg = solid_rect_draw(scene_rect(), Color::from_rgba8(16, 22, 34, 255));
    let hud = hud_overlay_draws(Color::from_rgba8(90, 210, 160, 255));

    for step in 0..4u32 {
        let x = 12.0 + f64::from(step) * 20.0;
        let moving = solid_rect_draw(
            Rect::new(x, 56.0, x + 28.0, 84.0),
            Color::from_rgba8(235, 96, 56, 255),
        );
        let mut draws = Vec::with_capacity(2 + hud.len());
        draws.push(bg.clone());
        draws.push(moving);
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
            .expect("retained suffix 2d frame");
        queue.submit([encoder.finish()]);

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
            .expect("reference 2d frame");

        assert_eq!(
            frame.suffix.cached.as_ref().map(|cache| cache.len),
            if step == 0 { None } else { Some(hud.len()) },
            "2d animated middle suffix cache state on step {step}"
        );
        assert_eq!(
            readback_view(&device, &queue, &dst),
            readback_view(&device, &queue, &expected),
            "step {step} 2d suffix pixels must match direct rasterization"
        );
    }
}

#[test]
fn retained_suffix_invalidates_on_change_and_handles_resize() {
    let Some((device, queue)) =
        pollster::block_on(crate::test_support::create_headless_device("retained suffix resize"))
    else {
        crate::testing::skip_if_no_gpu();
        return;
    };
    let mut frame = FrameGpu::new(&device, &queue);
    let mut reference = RasterGpu::new(&device, &queue);
    let bg = solid_rect_draw(scene_rect(), Color::from_rgba8(14, 20, 30, 255));
    let hud_a = hud_overlay_draws(Color::from_rgba8(72, 196, 232, 255));
    let hud_b = hud_overlay_draws(Color::from_rgba8(232, 140, 72, 255));

    let dst_small = target(&device, WIDTH, HEIGHT);
    let exp_small = target(&device, WIDTH, HEIGHT);
    let dst_large = target(&device, 192, 144);
    let exp_large = target(&device, 192, 144);

    // Step 0 & 1: warm up cache at 160x120.
    for step in 0..2u32 {
        let mut draws = vec![
            bg.clone(),
            solid_rect_draw(
                Rect::new(10.0 + f64::from(step) * 18.0, 58.0, 36.0 + f64::from(step) * 18.0, 82.0),
                Color::from_rgba8(230, 80, 60, 255),
            ),
        ];
        draws.extend(hud_a.iter().cloned());
        let mut encoder = device.create_command_encoder(&Default::default());
        frame
            .encode_plain(
                &draws,
                SceneFlags::from_draws(&draws),
                None,
                None,
                &dst_small,
                Affine::IDENTITY,
                Color::BLACK,
                &mut encoder,
                None,
            )
            .expect("warmup frame");
        queue.submit([encoder.finish()]);
        reference
            .render_draws(
                &draws,
                &exp_small,
                Affine::IDENTITY,
                None,
                TargetInit::Clear(ClearSettings::Viewport {
                    color: Color::BLACK,
                }),
            )
            .expect("reference warmup");
        assert_eq!(
            readback_view(&device, &queue, &dst_small),
            readback_view(&device, &queue, &exp_small)
        );
    }
    assert_eq!(
        frame.suffix.cached.as_ref().map(|c| (c.len, c.extent)),
        Some((hud_a.len(), (WIDTH, HEIGHT)))
    );

    // Step 2: resize to 192x144 with stable suffix -> cache re-rasterizes at new extent.
    let mut draws = vec![
        bg.clone(),
        solid_rect_draw(Rect::new(50.0, 58.0, 76.0, 82.0), Color::from_rgba8(230, 80, 60, 255)),
    ];
    draws.extend(hud_a.iter().cloned());
    let mut encoder = device.create_command_encoder(&Default::default());
    frame
        .encode_plain(
            &draws,
            SceneFlags::from_draws(&draws),
            None,
            None,
            &dst_large,
            Affine::scale(1.2),
            Color::BLACK,
            &mut encoder,
            None,
        )
        .expect("resized frame");
    queue.submit([encoder.finish()]);
    reference
        .render_draws(
            &draws,
            &exp_large,
            Affine::scale(1.2),
            None,
            TargetInit::Clear(ClearSettings::Viewport {
                color: Color::BLACK,
            }),
        )
        .expect("reference resized");
    assert_eq!(
        frame.suffix.cached.as_ref().map(|c| (c.len, c.extent)),
        Some((hud_a.len(), (192, 144)))
    );
    assert_eq!(
        readback_view(&device, &queue, &dst_large),
        readback_view(&device, &queue, &exp_large),
        "resized suffix pixels must match direct rasterization"
    );

    // Step 3: mutate the suffix inside the Push/Pop group -> invalidates cache immediately.
    let mut changed_draws = vec![
        bg,
        solid_rect_draw(Rect::new(68.0, 58.0, 94.0, 82.0), Color::from_rgba8(230, 80, 60, 255)),
    ];
    changed_draws.extend(hud_b.iter().cloned());
    let mut encoder = device.create_command_encoder(&Default::default());
    frame
        .encode_plain(
            &changed_draws,
            SceneFlags::from_draws(&changed_draws),
            None,
            None,
            &dst_large,
            Affine::scale(1.2),
            Color::BLACK,
            &mut encoder,
            None,
        )
        .expect("mutated suffix frame");
    queue.submit([encoder.finish()]);
    reference
        .render_draws(
            &changed_draws,
            &exp_large,
            Affine::scale(1.2),
            None,
            TargetInit::Clear(ClearSettings::Viewport {
                color: Color::BLACK,
            }),
        )
        .expect("reference mutated");
    assert!(
        frame.suffix.cached.is_none(),
        "mutating a draw inside the suffix group must invalidate the cache"
    );
    assert_eq!(
        readback_view(&device, &queue, &dst_large),
        readback_view(&device, &queue, &exp_large),
        "mutated suffix pixels must match direct rasterization"
    );
}
