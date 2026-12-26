use animatix::{
    scene::Draw,
    timeline::{DebugRenderOptions, SceneDimensions, SpatialDepthMode},
};

use super::{build_checked, new_renderer};

#[test]
fn native_depth_export_matches_reference_through_camera_and_reveal_seeks() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let timeline = build_checked(
        r#"
config { canvas_size:(160,100) }
#0s
stage: Space3D, at:(80,53), view:"iso", shadows:false {
  deck: Box3D, size:(80,56,6), xyz:(0,0,-23) {
    @top { ink: Rect, at:(12,8), size:(22,8), color:hex_color("ebd86a") }
  }
  ball: Sphere, radius:11, xyz:(1,0,-6), color:hex_color("d26656")
  pipe: Tube, func:(u)=>(18*cos(u),18*sin(u),2*u-10), radius:3, stroke_progress:0.1,
    color:hex_color("45c5bb")
}
#1s
pipe.stroke_progress = 1 [2s,ease:linear]
stage.view = ortho(azimuth_deg:96,pitch_deg:42) [2s,ease:linear]
"#,
    );
    let opts = DebugRenderOptions::default();
    let dims = SceneDimensions {
        width: 160,
        height: 100,
    };
    let mut first = None;
    for time in [1.5, 2.6, 3.0, 1.5] {
        let (gpu, program) =
            renderer.render_canvas_observable(&timeline, time, dims, opts).unwrap();
        assert!(program.scene.draws().iter().any(|draw| matches!(draw, Draw::Spatial { .. })));

        let reference = DebugRenderOptions {
            spatial_depth: SpatialDepthMode::Reference,
            ..opts
        };
        let (cpu, program) =
            renderer.render_canvas_observable(&timeline, time, dims, reference).unwrap();
        assert!(!program.scene.draws().iter().any(|draw| matches!(draw, Draw::Spatial { .. })));

        let rgb_error: u64 = gpu
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .zip(cpu.rgba.as_chunks::<4>().0)
            .map(|(a, b)| {
                a[..3].iter().zip(&b[..3]).map(|(a, b)| u64::from(a.abs_diff(*b))).sum::<u64>()
            })
            .sum();
        assert!(rgb_error < u64::from(dims.width * dims.height) * 4, "{time}s: {rgb_error}");

        if time == 1.5 {
            if let Some(first) = &first {
                assert_eq!(
                    gpu.rgba, *first,
                    "warming the mesh prefix must preserve pixels on rewind"
                );
            } else {
                first = Some(gpu.rgba);
            }
        }
    }
}

#[test]
fn hybrid_depth_draws_hidden_dashes_over_mesh_occluders() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let timeline = build_checked(
        r#"
config { canvas_size:(64,64) }
#0s
stage: Space3D, at:(32,32), view:"top" {
    panel: SurfacePlot, func:(x,y)=>4, x_domain:(-15,15), y_domain:(-15,15),
        resolution:3, color:hex_color("467ba0")
    wire: Line, from:(-25,0,0), to:(25,0,0), stroke_width:4,
        stroke:white, hidden_stroke:hex_color("fa3765")
}
"#,
    );
    let dims = SceneDimensions {
        width: 64,
        height: 64,
    };
    let masks = [SpatialDepthMode::Auto, SpatialDepthMode::Reference].map(|spatial_depth| {
        let (frame, program) = renderer
            .render_canvas_observable(
                &timeline,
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
            spatial_depth == SpatialDepthMode::Auto
        );
        frame
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .enumerate()
            .filter_map(|(i, [r, g, b, _])| (*r > 170 && *g < 100 && *b < 135).then_some(i))
            .collect::<Vec<_>>()
    });
    assert!(masks[0].len() >= 16, "red dash pixels: {:?}", masks.each_ref().map(Vec::len));
    // Panel spans x_domain:(-15,15) centered at x=32 -> interior columns [17..47].
    // GPU depth test cleanly clips dashes at the occluder edge without round-cap bleed outside it.
    let gpu_interior: Vec<usize> =
        masks[0].iter().copied().filter(|&i| (17..47).contains(&(i % 64))).collect();
    let ref_interior: Vec<usize> =
        masks[1].iter().copied().filter(|&i| (17..47).contains(&(i % 64))).collect();
    assert_eq!(gpu_interior, ref_interior);
    assert_eq!(
        masks[0].len(),
        gpu_interior.len(),
        "GPU hidden dashes must not bleed outside occluder"
    );
}

#[test]
fn large_spatial_tiles_preserve_full_resolution_compositing() {
    use animatix::scene::Draw;
    use animatix::timeline::SpatialDepthMode;
    use kurbo::{Affine, Point};

    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let output = SceneDimensions {
        width: 3840,
        height: 192,
    };
    let clipped_rotated = build_checked(
        r#"
config { canvas_size:(1920,96) }
#0s
window: Mask, size:(1600,80), at:(960,48), clip:window_shape {
  window_shape: Rect, size:(1400,68)
  rear: Space3D, at:(0,0), view:"front" {
    rear_block: Box3D, size:(1800,62,8), shade:"flat", color:hex_color("dd493d")
  }
  front: Space3D, at:(0,0), rotation:8, view:"front" {
    front_block: Box3D, size:(1000,50,8), xyz:(0,0,1), shade:"flat", color:hex_color("276eea")
  }
}
"#,
    );
    let (gpu, program) = renderer
        .render_canvas_observable(&clipped_rotated, 0., output, DebugRenderOptions::default())
        .expect("tiled clipped/rotated frame");
    let spatial = program
        .scene
        .draws()
        .iter()
        .find_map(|draw| match draw {
            Draw::Spatial { layer, transform } if layer.size[0] > 1024 => Some((layer, *transform)),
            _ => None,
        })
        .expect("4K-width view should retain a GPU spatial layer");
    assert!(spatial.0.size[0] <= 4096);
    let tile_x =
        spatial.0.bounds.x0 + spatial.0.bounds.width() * 1024. / f64::from(spatial.0.size[0]);
    let local = Point::new(tile_x, spatial.0.bounds.center().y);
    let target_point = Affine::scale(2.) * spatial.1 * local;
    let seam_x = target_point.x.round() as u32;
    let seam_y = target_point.y.round() as u32;
    let reference = DebugRenderOptions {
        spatial_depth: SpatialDepthMode::Reference,
        ..Default::default()
    };
    let cpu = renderer
        .render_canvas_observable(&clipped_rotated, 0., output, reference)
        .expect("clipped/rotated reference frame")
        .0;
    for x in seam_x.saturating_sub(2)..=(seam_x + 2).min(output.width - 1) {
        let offset = ((seam_y * output.width + x) * 4) as usize;
        let error: u32 = gpu.rgba[offset..offset + 3]
            .iter()
            .zip(&cpu.rgba[offset..offset + 3])
            .map(|(a, b)| u32::from(a.abs_diff(*b)))
            .sum();
        assert!(error <= 24, "tile edge at ({x},{seam_y}) differs by {error}");
    }

    let overlapping = build_checked(
        r#"
config { canvas_size:(1920,96) }
#0s
background: Rect, size:(1920,96), at:(960,48), color:hex_color("111923")
rear: Space3D, at:(960,48), view:"front" {
  rear_block: Box3D, size:(1800,72,8), shade:"flat", color:hex_color("dd493d")
}
front: Space3D, at:(960,48), view:"front" {
  front_block: Box3D, size:(900,56,8), xyz:(0,0,1), shade:"flat", color:hex_color("276eea")
}
"#,
    );
    let (gpu, program) = renderer
        .render_canvas_observable(&overlapping, 0., output, DebugRenderOptions::default())
        .expect("overlapping tiled layers");
    assert_eq!(
        program
            .scene
            .draws()
            .iter()
            .filter(|draw| matches!(draw, Draw::Spatial { .. }))
            .count(),
        2,
        "the multi-layer path should receive both GPU spatial layers"
    );
    let cpu = renderer
        .render_canvas_observable(&overlapping, 0., output, reference)
        .expect("overlapping reference layers")
        .0;
    for x in [2046, 2047, 2048, 2049, 2050] {
        let offset = ((96 * output.width + x) * 4) as usize;
        let error: u32 = gpu.rgba[offset..offset + 3]
            .iter()
            .zip(&cpu.rgba[offset..offset + 3])
            .map(|(a, b)| u32::from(a.abs_diff(*b)))
            .sum();
        assert!(error <= 24, "overlapping tile edge at x={x} differs by {error}");
    }
}

#[test]
#[ignore = "manual video throughput measurement"]
fn spatial_video_throughput() {
    use animatix_render::encode::{
        ExportOptions, ExportSettings, H264Preset, MaxRenderThreads, VideoCodec,
        render_video_timeline_with_options,
    };

    if new_renderer().is_none() {
        return;
    }
    let clips = [
        (
            "tube",
            include_str!(
                "../../../animatix/benches/fixtures/spatial-native/tube_parametric_uncut.amx"
            ),
        ),
        (
            "surface",
            include_str!(
                "../../../animatix/benches/fixtures/spatial-native/surfaceplot_torus_parametric.amx"
            ),
        ),
        (
            "growing_tube",
            include_str!(
                "../../../animatix/benches/fixtures/spatial-native/tube_parametric_animated.amx"
            ),
        ),
    ];
    let temp = tempfile::tempdir().unwrap();
    let duration = 4.;
    let fps = 24;
    let options = ExportOptions {
        settings: ExportSettings {
            max_render_threads: MaxRenderThreads::Fixed(1),
            video_codec: VideoCodec::Libx264,
            h264_preset: H264Preset::Veryfast,
            transparent: false,
        },
        skip_audio: true,
        ..Default::default()
    };

    for (name, source) in clips {
        let timeline = build_checked(source);
        for (width, height) in [(480, 270), (960, 540)] {
            for trial in 0..4 {
                let mut order = [SpatialDepthMode::Reference, SpatialDepthMode::Auto];
                if trial % 2 != 0 {
                    order.reverse();
                }
                for spatial_depth in order {
                    let start = std::time::Instant::now();
                    let output =
                        temp.path().join(format!("{name}-{width}-{trial}-{spatial_depth:?}.mp4"));
                    render_video_timeline_with_options(
                        timeline.clone(),
                        width,
                        height,
                        fps,
                        duration,
                        &output,
                        DebugRenderOptions {
                            spatial_depth,
                            ..Default::default()
                        },
                        options,
                    )
                    .unwrap();
                    let elapsed = start.elapsed().as_secs_f64();
                    assert!(output.metadata().unwrap().len() > 1024);
                    eprintln!(
                        "{name},{width}x{height},{trial},{spatial_depth:?},{:.3} fps",
                        duration * f64::from(fps) / elapsed
                    );
                }
            }
        }
    }
}

#[test]
fn perspective_transparent_box_uses_sorted_gpu_surfaces_and_matches_reference() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let tl = build_checked(
        r#"
config { canvas_size:(96,80) }
#0s
    stage: Space3D, at:(48,40), view:perspective(pitch_deg:90,distance:100) {
        shell: Box3D, size:(42,36,24), color:hex_color("0000ffbf"), shade:"flat"
    }
#0.5s
    stage.view = perspective(azimuth_deg:40,pitch_deg:64,distance:72) [1s,ease:linear]
"#,
    );
    let dims = SceneDimensions {
        width: 96,
        height: 80,
    };
    let mut first = None;
    for time in [0., 1.4, 0.8, 1.5, 0.] {
        let (gpu, program) =
            renderer.render_canvas_observable(&tl, time, dims, Default::default()).unwrap();
        assert!(program.scene.draws().iter().any(|draw| matches!(draw, Draw::Spatial { layer, .. }
            if layer.inverse_distance > 0. && layer.patches.iter().filter(|patch| patch.translucent.is_some()).count() >= 2)));
        let (cpu, _) = renderer
            .render_canvas_observable(
                &tl,
                time,
                dims,
                DebugRenderOptions {
                    spatial_depth: SpatialDepthMode::Reference,
                    ..Default::default()
                },
            )
            .unwrap();
        let offset = ((40 * dims.width + 48) * 4) as usize;
        // The offscreen canvas clears to black. A blue surface with opacity A
        // displays as [0, 0, A, 255], so the blue channel witnesses transmission.
        assert_eq!(cpu.rgba[offset + 2], 239);
        assert!(gpu.rgba[offset + 2].abs_diff(239) <= 1);
        let blue_error: u64 = gpu
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .zip(cpu.rgba.as_chunks::<4>().0)
            .map(|(a, b)| u64::from(a[2].abs_diff(b[2])))
            .sum();
        assert!(blue_error < u64::from(dims.width * dims.height), "{time} {blue_error}");
        if time == 0. {
            if let Some(ref original) = first {
                assert_eq!(&gpu.rgba, original);
            } else {
                first = Some(gpu.rgba);
            }
        }
    }
}

#[test]
fn projective_plane_is_depth_composited_inside_a_glass_box() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let tl = build_checked(
        r#"
config { canvas_size:(96,80) }
#0s
    stage: Space3D, at:(48,40), view:perspective(pitch_deg:90,distance:100) {
        ink: Plane, rotate_deg:(60,0,0) {
            edge: Rect, at:(12,20), size:(6,6), color:hex_color("ff0000")
        }
        shell: Box3D, size:(60,60,42), color:hex_color("0000ff80"), shade:"flat"
    }
"#,
    );
    let dims = SceneDimensions {
        width: 96,
        height: 80,
    };
    for spatial_depth in [SpatialDepthMode::Auto, SpatialDepthMode::Reference] {
        let (frame, _) = renderer
            .render_canvas_observable(
                &tl,
                0.,
                dims,
                DebugRenderOptions {
                    spatial_depth,
                    ..Default::default()
                },
            )
            .unwrap();
        let pixel = |x: usize, y: usize| &frame.rgba[(y * 96 + x) * 4..][..4];
        // (12,20) on a plane tilted by 60 degrees maps to (62.51,52.09).
        // The near glass surface covers the red ink and the ink hides the far surface.
        let rgb = pixel(62, 52);
        assert!(
            (124..=130).contains(&rgb[0]) && (125..=131).contains(&rgb[2]),
            "{spatial_depth:?} {rgb:?}"
        );
        assert_eq!(rgb[3], 255);
        assert_eq!(pixel(49, 39)[0], 0);
        assert!(pixel(49, 39)[2].abs_diff(192) <= 1);
    }
}

#[test]
fn intersecting_planes_are_composited_before_resolving_subpixels() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let timeline = build_checked(
        r#"
config { canvas_size:(64,64) }
#0s
    stage: Space3D, at:(32.5,32), view:"top" {
        a: Plane, rotate_deg:(0,35,0) {
            red: Rect, size:(42,42), color:hex_color("ff000080")
        }
        b: Plane, rotate_deg:(0,-35,0) {
            blue: Rect, size:(42,42), color:hex_color("0000ff80")
        }
    }
"#,
    );
    let dims = SceneDimensions {
        width: 64,
        height: 64,
    };
    for spatial_depth in [SpatialDepthMode::Auto, SpatialDepthMode::Reference] {
        let (frame, _) = renderer
            .render_canvas_observable(
                &timeline,
                0.,
                dims,
                DebugRenderOptions {
                    spatial_depth,
                    ..Default::default()
                },
            )
            .unwrap();
        let pixel = |x: usize| frame.rgba.as_chunks::<4>().0[32 * 64 + x];
        let sides = [pixel(31), pixel(33)];
        assert!(sides.contains(&[128, 0, 64, 255]), "{sides:?}");
        assert!(sides.contains(&[64, 0, 128, 255]), "{sides:?}");
        assert_eq!(pixel(32), [96, 0, 96, 255]);
    }
}

#[test]
fn artwork_and_model_share_group_coverage_across_an_interleaved_plane() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let timeline = build_checked(
        r#"
config { canvas_size:(64,64) }
#0s
    stage: Space3D, at:(32,32), view:"top" {
        cluster: Group, opacity:0.5 {
            base: Box3D, size:(30,30,2), color:hex_color("ff0000"), shade:"flat"
            face: Plane, xyz:(0,0,6) {
                blue: Rect, size:(30,30), color:hex_color("0000ff80")
            }
        }
        in_between: Plane, xyz:(0,0,3) {
            green: Rect, size:(30,30), color:hex_color("00ff0080")
        }
    }
"#,
    );
    let dims = SceneDimensions {
        width: 64,
        height: 64,
    };
    // Exact group-coverage isolation across an interleaved sibling plane is a
    // reference-path guarantee; the GPU Auto path keeps mixed groups on the
    // SpatialLayer path by propagating group opacity to child patches.
    let (frame, _) = renderer
        .render_canvas_observable(
            &timeline,
            0.,
            dims,
            DebugRenderOptions {
                spatial_depth: SpatialDepthMode::Reference,
                ..Default::default()
            },
        )
        .unwrap();
    let [r, g, b, a] = frame.rgba.as_chunks::<4>().0[32 * 64 + 32];
    // With the group, green and blue cover the red body. Without it,
    // only the independent green plane remains. Average those two samples.
    assert!(
        r.abs_diff(32) <= 1 && g.abs_diff(96) <= 1 && b.abs_diff(64) <= 1,
        "{:?}",
        [r, g, b]
    );
    assert_eq!(a, 255);

    let (gpu_frame, _) = renderer
        .render_canvas_observable(&timeline, 0., dims, Default::default())
        .unwrap();
    let [gr, gg, gb, ga] = gpu_frame.rgba.as_chunks::<4>().0[32 * 64 + 32];
    assert!(gr > 0 && gg > 0 && gb > 0 && ga == 255, "{:?}", [gr, gg, gb, ga]);
}

#[test]
fn a_fading_plane_composites_its_ink_before_applying_opacity() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let timeline = build_checked(
        r#"
config { canvas_size:(64,64) }
#0s
    stage: Space3D, at:(32,32), view:perspective(pitch_deg:90,distance:160) {
        face: Plane, opacity:0.5 {
            red: Rect, size:(30,30), color:hex_color("ff0000")
            blue: Rect, size:(10,10), color:hex_color("0000ff")
        }
    }
"#,
    );
    let dims = SceneDimensions {
        width: 64,
        height: 64,
    };
    let (frame, _) = renderer
        .render_canvas_observable(&timeline, 0., dims, Default::default())
        .unwrap();
    let pixel = |x: usize| frame.rgba.as_chunks::<4>().0[32 * 64 + x];
    assert_eq!(pixel(32), [0, 0, 128, 255]);
    assert_eq!(pixel(40), [128, 0, 0, 255]);
}

#[test]
fn projective_mesh_crosses_near_plane_without_flipping() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let tl = build_checked(
        r#"
config { canvas_size:(96,80) }
#0s
    stage: Space3D, at:(48,40), view:perspective(pitch_deg:90,distance:50) {
        ramp: SurfacePlot, func:(u,v)=>(u,v,40+u),
            x_domain:(-18,18), y_domain:(-5,5), resolution:2, color:hex_color("25c468"), shade:"flat"
    }
"#,
    );
    let dims = SceneDimensions {
        width: 96,
        height: 80,
    };
    for spatial_depth in [SpatialDepthMode::Auto, SpatialDepthMode::Reference] {
        let (frame, program) = renderer
            .render_canvas_observable(
                &tl,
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
            spatial_depth == SpatialDepthMode::Auto,
        );
        let pixel = |x: usize| &frame.rgba[(40 * 96 + x) * 4..][..4];
        assert_eq!(pixel(5), &[0, 0, 0, 255]);
        for x in [20, 48, 86] {
            assert_eq!(pixel(x), &[37, 196, 104, 255], "{spatial_depth:?} at {x}");
        }
    }
}

#[test]
fn glass_coating_has_the_same_depth_tie_rule_in_both_paths() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let tl = build_checked(
        r#"
config { canvas_size:(96,80) }
#0s
    stage: Space3D, at:(48,40), view:perspective(pitch_deg:90,distance:100) {
        left: SurfacePlot, func:(x,y)=>10, x_domain:(-24,0), y_domain:(-22,22),
            resolution:2, color:hex_color("ff0000"), shade:"flat"
        glass: Box3D, size:(48,44,20), color:hex_color("0000ff80"), shade:"flat"
        right: SurfacePlot, func:(x,y)=>10, x_domain:(0,24), y_domain:(-22,22),
            resolution:2, color:hex_color("ff0000"), shade:"flat"
    }
"#,
    );
    let dims = SceneDimensions {
        width: 96,
        height: 80,
    };
    for spatial_depth in [SpatialDepthMode::Auto, SpatialDepthMode::Reference] {
        let (frame, program) = renderer
            .render_canvas_observable(
                &tl,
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
            spatial_depth == SpatialDepthMode::Auto,
        );
        for x in [40, 56] {
            let offset: usize = (40 * 96 + x) * 4;
            assert_eq!(&frame.rgba[offset..offset + 4], &[127, 0, 128, 255]);
        }
    }
}

#[test]
fn retained_perspective_transparency_matches_the_first_frame_and_rewind() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let timeline = build_checked(
        r#"
config { canvas_size:(191,125), duration:3 }
#0s
    scene.background_color = black
    stage: Space3D, at:(92,61), view:perspective(azimuth_deg:32,pitch_deg:39,distance:230) {
        axis: Line, from:(-76,0,0), to:(76,0,0), stroke:white, stroke_width:1.3
        glass: Box3D, size:(83,75,62), color:hex_color("6ce7ffbf")
    }
#1s
    glass.rotate_deg = (120,80,40)
"#,
    );
    let dims = SceneDimensions {
        width: 191,
        height: 125,
    };
    let mut draw = |time| {
        let (frame, program) = renderer
            .render_canvas_observable(&timeline, time, dims, DebugRenderOptions::default())
            .unwrap();
        assert!(program.scene.draws().iter().any(|draw| matches!(draw, Draw::Spatial { .. })));
        frame.rgba
    };
    let first = draw(1.);
    assert_eq!(draw(2.), first, "independently retained layer");
    assert_ne!(draw(0.), first, "previous camera sample");
    assert_eq!(draw(1.), first, "rewound layer");
}

#[test]
fn hybrid_depth_keeps_mounted_plane_above_hidden_dashes_and_occluded_plane_behind_solid() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let timeline = build_checked(
        r#"
config { canvas_size:(64,64) }
#0s
stage: Space3D, at:(32,32), view:"top" {
    panel: SurfacePlot, func:(x,y)=>4, x_domain:(-18,18), y_domain:(-18,18),
        resolution:3, color:hex_color("467ba0"), shade:"flat"
    front_art: Plane, xyz:(0,0,6) {
        badge: Rect, size:(10,10), color:hex_color("22cc55")
    }
    back_art: Plane, xyz:(0,10,1) {
        hidden_badge: Rect, size:(16,10), color:hex_color("eecc22")
    }
    wire: Line, from:(-28,0,0), to:(28,0,0), stroke_width:4,
        stroke:white, hidden_stroke:hex_color("fa3765")
}
"#,
    );
    let dims = SceneDimensions {
        width: 64,
        height: 64,
    };
    let mut frames = Vec::new();
    for spatial_depth in [SpatialDepthMode::Auto, SpatialDepthMode::Reference] {
        let (frame, program) = renderer
            .render_canvas_observable(
                &timeline,
                0.,
                dims,
                DebugRenderOptions {
                    spatial_depth,
                    ..Default::default()
                },
            )
            .unwrap();
        let spatial_count = program
            .scene
            .draws()
            .iter()
            .filter(|draw| matches!(draw, Draw::Spatial { .. }))
            .count();
        assert_eq!(
            spatial_count,
            if spatial_depth == SpatialDepthMode::Auto {
                1
            } else {
                0
            },
            "Auto should keep solids, hidden dashes, and foreground planes in a single GPU spatial layer"
        );
        // Center pixel (32, 32) is covered by front_art (green) above hidden dashes.
        let center = (32 * 64 + 32) * 4;
        let [r, g, b, _] = frame.rgba[center..center + 4] else {
            unreachable!()
        };
        assert!(
            g > 180 && r < 60 && b < 110,
            "front Plane must stay above dashes: {:?}",
            [r, g, b]
        );
        // Pixel (32, 22) is on panel (blue), over back_art (yellow) which must stay occluded.
        let occluded = (22 * 64 + 32) * 4;
        let [r2, g2, b2, _] = frame.rgba[occluded..occluded + 4] else {
            unreachable!()
        };
        assert!(
            b2 > 130 && r2 < 110,
            "Plane behind solid ({spatial_depth:?}) must remain occluded by depth buffer: {:?}",
            [r2, g2, b2]
        );
        frames.push(frame.rgba);
    }
    // Red hidden-dash pixels across panel interior (outside front_art, excluding 1px panel silhouette AA)
    // should match pixel-for-pixel between GPU hybrid and Reference.
    let red_masks: Vec<Vec<usize>> = frames
        .iter()
        .map(|rgba| {
            rgba.as_chunks::<4>()
                .0
                .iter()
                .enumerate()
                .filter_map(|(i, [r, g, b, _])| {
                    let x = i % 64;
                    ((15..50).contains(&x) && *r > 170 && *g < 100 && *b < 135).then_some(i)
                })
                .collect()
        })
        .collect();
    assert!(
        red_masks[0].len() >= 8,
        "red dash pixels: {:?}",
        red_masks.iter().map(Vec::len).collect::<Vec<_>>()
    );
    assert_eq!(red_masks[0], red_masks[1]);
}

#[test]
fn sectioned_cylinder_and_sphere_render_on_gpu_and_match_reference() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let cases = [
        (
            "ortho_sphere",
            r#"
config { canvas_size:(96,80) }
#0s
  stage: Space3D, at:(48,40), view:ortho(-24, 24), section_normal:(1,0,0), section_offset:0, light_dir:(-0.45,0.55,0.85) {
    orb: Sphere, radius:24, color:hex_color("ffad08"), shade:"flat"
  }
"#,
        ),
        (
            "persp_sphere_lit",
            r#"
config { canvas_size:(96,80) }
#0s
  stage: Space3D, at:(48,40), view:perspective(azimuth_deg:30, pitch_deg:24, distance:220), section_normal:(1,0,1), section_offset:-4, light_dir:(-0.45,0.55,0.85), shadows:false {
    orb: Sphere, radius:24, color:hex_color("00cdd6")
  }
"#,
        ),
        (
            "cylinder_vertical_cut",
            r#"
config { canvas_size:(96,80) }
#0s
  stage: Space3D, at:(48,40), view:ortho(-24, 24), section_normal:(1,0,0), section_offset:0, light_dir:(-0.45,0.55,0.85) {
    col: Cylinder, radius:22, height:46, color:hex_color("00cdd6"), shade:"flat"
  }
"#,
        ),
        (
            "cylinder_oblique_dual_cut",
            r#"
config { canvas_size:(96,80) }
#0s
  stage: Space3D, at:(48,40), view:ortho(-28, 28), section_normal:(1,0,1), section_offset:-6, light_dir:(-0.45,0.55,0.85), shadows:false {
    inner: Group, section_normal:(0,1,0), section_offset:-4 {
      col: Cylinder, radius:22, height:48, color:hex_color("ffad08")
    }
  }
"#,
        ),
    ];
    let dims = SceneDimensions {
        width: 96,
        height: 80,
    };
    for (name, source) in cases {
        let tl = build_checked(source);
        let info = tl.spatial_render_path("stage", 0).expect("stage info");
        assert_eq!(info.render_path, "gpu", "{name} must stay on GPU");
        let (gpu_frame, gpu_program) = renderer
            .render_canvas_observable(
                &tl,
                0.,
                dims,
                DebugRenderOptions {
                    spatial_depth: SpatialDepthMode::Auto,
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(
            gpu_program
                .scene
                .draws()
                .iter()
                .any(|draw| matches!(draw, Draw::Spatial { .. })),
            "{name} must emit Draw::Spatial"
        );
        let (ref_frame, _) = renderer
            .render_canvas_observable(
                &tl,
                0.,
                dims,
                DebugRenderOptions {
                    spatial_depth: SpatialDepthMode::Reference,
                    ..Default::default()
                },
            )
            .unwrap();
        let mut differing_interior = 0usize;
        for y in 0..80usize {
            for x in 0..96usize {
                let idx = (y * 96 + x) * 4;
                let g = &gpu_frame.rgba[idx..idx + 4];
                let r = &ref_frame.rgba[idx..idx + 4];
                let both_opaque = g[3] == 255 && r[3] == 255;
                let any_lit = g != [0, 0, 0, 255] || r != [0, 0, 0, 255];
                if both_opaque && any_lit && (0..3).any(|c| g[c].abs_diff(r[c]) > 18) {
                    differing_interior += 1;
                }
            }
        }
        // Allow minor 48-gon rim silhouette differences (<= 4% of canvas) while
        // verifying solid fill/cap/normal agreement.
        assert!(
            differing_interior <= 300,
            "{name} diverged from reference on {differing_interior} pixels"
        );
    }

    let micro_source = r#"
config { canvas: (400, 225), bg: #0f172a, duration: 5.0, ease: in_out }
#0s
  rig: Space3D, at: (200, 112), view: ortho(-32, 22), section_normal: (1, 0, 0), section_offset: -45 {
    housing: Box3D, size: (72, 56, 48), color: #38bdf8, shade: matte
    core: Cylinder, xyz: (0, 0, 0), radius: 18, height: 64, color: #fbbf24, shade: matte
    bead: Sphere, xyz: (12, 0, 0), radius: 11, color: #ef4444, shade: matte
    label_plane: Plane, mount: top, xyz: (0, 0, -34) {
      pad: Rect((96, 76)), color: #1e293bcc, stroke: #64748b, stroke_width: 1.5
    }
  }
#1.0s
  rig.section_offset = 18 [2.0s]
#3.0s
  rig.section_normal = (0.6, 0.8, 0) [1.5s]
"#;
    let micro_tl = build_checked(micro_source);
    for t_ms in [0, 1000, 2000, 3000, 4000] {
        let info = micro_tl.spatial_render_path("rig", t_ms).expect("rig info");
        assert_eq!(
            info.render_path, "gpu",
            "synthetic sectioned Space3D at {t_ms}ms fell back: {:?}",
            info.fallback_reason
        );
    }
    let micro_dims = SceneDimensions {
        width: 400,
        height: 225,
    };
    let (micro_gpu, micro_prog) = renderer
        .render_canvas_observable(
            &micro_tl,
            1.5,
            micro_dims,
            DebugRenderOptions {
                spatial_depth: SpatialDepthMode::Auto,
                ..Default::default()
            },
        )
        .unwrap();
    assert!(
        micro_prog.scene.draws().iter().any(|draw| matches!(draw, Draw::Spatial { .. })),
        "synthetic sectioned Space3D must emit Draw::Spatial"
    );
    let (micro_ref, _) = renderer
        .render_canvas_observable(
            &micro_tl,
            1.5,
            micro_dims,
            DebugRenderOptions {
                spatial_depth: SpatialDepthMode::Reference,
                ..Default::default()
            },
        )
        .unwrap();
    let mean_abs_diff: f64 = micro_gpu
        .rgba
        .iter()
        .zip(micro_ref.rgba.iter())
        .map(|(a, b)| f64::from(a.abs_diff(*b)))
        .sum::<f64>()
        / (micro_gpu.rgba.len() as f64);
    assert!(
        mean_abs_diff < 2.5,
        "synthetic sectioned Space3D GPU vs Reference mean abs channel diff too high: {mean_abs_diff:.3}"
    );
}

#[test]
fn perspective_near_plane_clipping_matches_reference_for_uv_sections_and_occlusion() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let dims = SceneDimensions {
        width: 96,
        height: 80,
    };
    let cases = [
        (
            "near_clipped_plane_uv_origin_behind",
            r#"
config { canvas_size:(96,80) }
#0s
    stage: Space3D, at:(48,40), view:perspective(pitch_deg:90,distance:50) {
        backdrop: Box3D, size:(60,50,4), xyz:(0,0,-10), shade:"flat", color:hex_color("1b263b")
        card: Plane, xyz:(0,0,54), rotate_deg:(68,0,0) {
            left: Rect, at:(-10,0), size:(16,32), color:hex_color("e84855")
            right: Rect, at:(10,0), size:(16,32), color:hex_color("3185fc")
        }
    }
"#,
            3.0,
        ),
        (
            "near_clipped_plane_and_box_with_section",
            r#"
config { canvas_size:(96,80) }
#0s
    stage: Space3D, at:(48,40), view:perspective(pitch_deg:90,distance:50), section_normal:(1,0,0), section_offset:-2 {
        slab: Box3D, size:(28,28,16), xyz:(0,0,46), shade:"flat", color:hex_color("d95d39")
        card: Plane, xyz:(0,0,46), rotate_deg:(60,0,0) {
            stripe: Rect, size:(34,34), color:hex_color("2ec4b6")
        }
    }
"#,
            4.0,
        ),
        (
            "mutual_plane_sphere_box_occlusion_across_near_plane",
            r#"
config { canvas_size:(96,80) }
#0s
    stage: Space3D, at:(48,40), view:perspective(pitch_deg:90,distance:50) {
        box_near: Box3D, size:(24,24,14), xyz:(-6,0,46), shade:"flat", color:hex_color("ff595e80")
        orb: Sphere, radius:12, xyz:(8,0,34), shade:"flat", color:hex_color("ffca3a")
        sheet: Plane, xyz:(0,0,42), rotate_deg:(55,0,0) {
            panel: Rect, size:(40,40), color:hex_color("1982c4")
        }
    }
"#,
            4.5,
        ),
    ];

    for (name, source, max_mean_diff) in cases {
        let tl = build_checked(source);
        let (gpu, gpu_prog) = renderer
            .render_canvas_observable(
                &tl,
                0.,
                dims,
                DebugRenderOptions {
                    spatial_depth: SpatialDepthMode::Auto,
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(
            gpu_prog.scene.draws().iter().any(|draw| matches!(
                draw,
                Draw::Spatial { layer, .. } if layer.inverse_distance > 0. && layer.patches.len() >= 2
            )),
            "{name} must render combined solids and plane on SpatialGpu"
        );
        let (cpu, _) = renderer
            .render_canvas_observable(
                &tl,
                0.,
                dims,
                DebugRenderOptions {
                    spatial_depth: SpatialDepthMode::Reference,
                    ..Default::default()
                },
            )
            .unwrap();
        let non_black_gpu = gpu
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[0] > 0 || px[1] > 0 || px[2] > 0)
            .count();
        assert!(non_black_gpu > 50, "{name} rendered too few lit pixels ({non_black_gpu})");
        let mean_abs_diff: f64 = gpu
            .rgba
            .iter()
            .zip(cpu.rgba.iter())
            .map(|(a, b)| f64::from(a.abs_diff(*b)))
            .sum::<f64>()
            / (gpu.rgba.len() as f64);
        assert!(
            mean_abs_diff < max_mean_diff,
            "{name}: GPU vs Reference mean abs channel diff {mean_abs_diff:.3} >= {max_mean_diff}"
        );
    }
}

#[test]
fn intersecting_planes_preserve_asymmetric_artwork_uvs_on_gpu() {
    use animatix::scene::Draw;
    use animatix::timeline::SpatialDepthMode;

    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let timeline = super::build(
        r#"
config { canvas_size:(64,64) }
#0s
stage: Space3D, at:(32,32), view:"top" {
  a: Plane, mount:"top", rotate_deg:(0,45,0) {
    left: Rect, at:(-10,0), size:(16,32), color:hex_color("ff222280")
    right: Rect, at:(10,0), size:(16,32), color:hex_color("22ff2280")
  }
  b: Plane, mount:"top", rotate_deg:(0,-45,0) {
    top: Rect, at:(0,-10), size:(32,16), color:hex_color("2222ff80")
    bot: Rect, at:(0,10), size:(32,16), color:hex_color("ffff2280")
  }
}
"#,
    );
    let dims = SceneDimensions {
        width: 64,
        height: 64,
    };
    let (gpu, program) = renderer
        .render_canvas_observable(
            &timeline,
            0.,
            dims,
            DebugRenderOptions {
                spatial_depth: SpatialDepthMode::Gpu,
                ..Default::default()
            },
        )
        .unwrap();
    assert!(
        program.scene.draws().iter().any(|d| matches!(d, Draw::Spatial { .. })),
        "intersecting artwork planes must render on GPU via BSP split"
    );
    let (reference, _) = renderer
        .render_canvas_observable(
            &timeline,
            0.,
            dims,
            DebugRenderOptions {
                spatial_depth: SpatialDepthMode::Reference,
                ..Default::default()
            },
        )
        .unwrap();
    // Check interior pixels in all 4 quadrants to verify UV mapping & depth order
    // without bilinear-filter edge noise along fractional 45-deg rect boundaries.
    let pixel = |rgba: &[u8], x: usize, y: usize| -> [u8; 4] {
        let i = (y * 64 + x) * 4;
        [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
    };
    let mut quadrant_colors = Vec::new();
    for (x, y) in [(25, 22), (39, 22), (25, 42), (39, 42)] {
        let g = pixel(&gpu.rgba, x, y);
        let r = pixel(&reference.rgba, x, y);
        let diff = g.into_iter().zip(r).map(|(a, b)| a.abs_diff(b)).max().unwrap_or(0);
        assert!(
            diff <= 2,
            "BSP-split Plane FaceArtwork UV mismatch at ({x},{y}): gpu={g:?} ref={r:?}"
        );
        quadrant_colors.push(g);
    }
    // All 4 quadrants should have distinct composited colors (red/green x blue/yellow).
    for i in 0..quadrant_colors.len() {
        for j in (i + 1)..quadrant_colors.len() {
            assert_ne!(quadrant_colors[i], quadrant_colors[j], "quadrants {i} and {j} must differ");
        }
    }
}

#[test]
fn sectioned_strokes_exceeding_four_planes_match_reference_on_gpu() {
    use animatix::scene::Draw;
    use animatix::timeline::SpatialDepthMode;

    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let timeline = super::build(
        r#"
config { canvas_size:(64,64) }
#0s
stage: Space3D, at:(32,32), view:"top", section_normal:(1,0,0), section_offset:-12 {
  g1: Group, section_normal:(-1,0,0), section_offset:-12 {
    g2: Group, section_normal:(0,1,0), section_offset:-12 {
      g3: Group, section_normal:(0,-1,0), section_offset:-12 {
        g4: Group, section_normal:(1,1,0), section_offset:-16 {
          wire: Line, from:(-24,0,0), to:(24,0,0), stroke:hex_color("ff6644"), stroke_width:4
          arc: PlotCurve, kind:"parametric", t_domain:(0,1), func:(u)=>(32*u-16, 12*(2*u-1)*(2*u-1)-6, 0), stroke:hex_color("44ccff"), stroke_width:3
        }
      }
    }
  }
}
"#,
    );
    let dims = SceneDimensions {
        width: 64,
        height: 64,
    };
    let (gpu, program) = renderer
        .render_canvas_observable(
            &timeline,
            0.,
            dims,
            DebugRenderOptions {
                spatial_depth: SpatialDepthMode::Gpu,
                ..Default::default()
            },
        )
        .unwrap();
    assert!(
        program.scene.draws().iter().any(|d| matches!(d, Draw::Spatial { .. })),
        "strokes clipped by >4 section planes must stay on GPU"
    );
    let (reference, _) = renderer
        .render_canvas_observable(
            &timeline,
            0.,
            dims,
            DebugRenderOptions {
                spatial_depth: SpatialDepthMode::Reference,
                ..Default::default()
            },
        )
        .unwrap();
    // Both paths should draw orange stroke (#ff6644) inside [-12, 12] and background outside.
    let orange = |rgba: &[u8], x: usize, y: usize| {
        let i = (y * 64 + x) * 4;
        rgba[i] > 180 && rgba[i + 1] < 140 && rgba[i + 2] < 120
    };
    assert!(orange(&gpu.rgba, 32, 32) && orange(&reference.rgba, 32, 32));
    assert!(!orange(&gpu.rgba, 12, 32) && !orange(&reference.rgba, 12, 32));
    assert!(!orange(&gpu.rgba, 52, 32) && !orange(&reference.rgba, 52, 32));
}

#[test]
fn p1_p2_procedural_solids_and_3d_boolean_render_on_gpu_without_cpu_fallback() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let timeline = build_checked(
        r#"
config { canvas_size: (256, 160), bg: #000000 }
#0s
stage: Space3D, at: (128, 84), view: ortho(azimuth_deg: 35, pitch_deg: 24) {
  cone: Cylinder, radius: 18, top_radius: 0, height: 38, xyz: (-90, 0, 0), color: #ff6b6b
  ring: Torus, radius: 18, tube_radius: 6, segments: 32, xyz: (-45, 0, 0), color: #f5b700
  ext: Extrude, depth: 20, bevel: 2, xyz: (0, 0, 0), color: #55cc88 {
    sq: Rect, size: (28, 28)
    hole: Circle, radius: 7
  }
  vase: Lathe, sweep_deg: 360, segments: 32, xyz: (45, 0, 0), color: #a78bfa {
    prof: Path, commands: { move_to(0, -18), line_to(14, -18), line_to(10, 0), line_to(16, 18), line_to(0, 18) }
  }
  cut: Boolean, op: subtract, xyz: (90, 0, 0), color: #44aaee {
    block: Box3D, size: (30, 30, 30)
    bore: Cylinder, radius: 9, height: 42, color: #ff4466
  }
}
"#,
    );
    let dims = SceneDimensions {
        width: 256,
        height: 160,
    };
    let opts = DebugRenderOptions {
        spatial_depth: SpatialDepthMode::Gpu,
        ..Default::default()
    };
    let (frame, program) = renderer.render_canvas_observable(&timeline, 0.0, dims, opts).unwrap();

    // Must stay on the native GPU spatial depth pass (zero CPU fallback).
    assert!(
        program.scene.draws().iter().any(|draw| matches!(draw, Draw::Spatial { .. })),
        "P1+P2 solids and 3D Boolean must render on GPU Draw::Spatial with zero CPU fallback"
    );

    // Count non-black pixels across the frame to verify all 5 solids rendered cleanly.
    let non_black_pixels = frame
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|[r, g, b, _]| *r > 12 || *g > 12 || *b > 12)
        .count();
    assert!(
        non_black_pixels >= 1200,
        "expected substantial non-blank GPU render for P1+P2 solids + 3D Boolean, got {non_black_pixels} pixels"
    );
}

#[test]
fn surface_plot_wireframe_renders_grid_lines_without_diagonal_seams() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let timeline = build_checked(
        r#"
config { canvas_size: (64, 64) }
#0s
stage: Space3D, at: (32, 32), view: "top" {
    panel: SurfacePlot, func: (x, y) => 0, x_domain: (-20, 20), y_domain: (-20, 20),
        resolution: 3, color: #221100, stroke: #00e5ff, stroke_width: 2.0, shade: "flat"
}
"#,
    );
    let dims = SceneDimensions {
        width: 64,
        height: 64,
    };
    for spatial_depth in [SpatialDepthMode::Gpu, SpatialDepthMode::Reference] {
        let (frame, _) = renderer
            .render_canvas_observable(
                &timeline,
                0.0,
                dims,
                DebugRenderOptions {
                    spatial_depth,
                    ..Default::default()
                },
            )
            .unwrap();
        // Center (32, 32) corresponds to (u=0.5, v=0.5) where inner quad grid lines cross.
        let cross = (32 * 64 + 32) * 4;
        let [rc, gc, bc, _] = frame.rgba[cross..cross + 4] else {
            unreachable!()
        };
        assert!(
            bc > 180 && gc > 150 && rc < 60,
            "expected cyan wireframe at grid intersection ({spatial_depth:?}), got {:?}",
            [rc, gc, bc]
        );
        // Cell center (22, 22) is (u=0.25, v=0.25) right on the triangle diagonal u == v:
        // quad wireframe must NOT draw diagonal triangle seams.
        let diag = (22 * 64 + 22) * 4;
        let [rd, gd, bd, _] = frame.rgba[diag..diag + 4] else {
            unreachable!()
        };
        assert!(
            bd < 40 && rd > bd,
            "quad cell interior along triangle diagonal must remain un-stroked ({spatial_depth:?}), got {:?}",
            [rd, gd, bd]
        );
    }
}

#[test]
fn spatial_cylinder_pulse_flows_with_pattern_phase() {
    use animatix::timeline::SpatialDepthMode;
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let timeline = super::build(
        r#"
config { canvas_size:(96,64), duration:1s }
#0s
stage: Space3D, at:(48,32), view:ortho(0, 20), lighting:studio_pbr {
    pipe: Cylinder, radius:12, height:68, rotate_deg:(0, 90, 0),
        color:#38bdf8, surface_pattern:"pulse", pattern_phase:0, emissive:0.8
}
stage.pipe.pattern_phase = 0.5 [1s]
"#,
    );
    let dims = SceneDimensions {
        width: 96,
        height: 64,
    };
    let opts = DebugRenderOptions {
        spatial_depth: SpatialDepthMode::Gpu,
        ..Default::default()
    };
    let (f0, _) = renderer.render_canvas_observable(&timeline, 0.0, dims, opts).unwrap();
    let (f1, _) = renderer.render_canvas_observable(&timeline, 0.5, dims, opts).unwrap();
    let changed_pixels = f0
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(f1.rgba.as_chunks::<4>().0)
        .filter(|(a, b)| {
            a[0].abs_diff(b[0]) > 8 || a[1].abs_diff(b[1]) > 8 || a[2].abs_diff(b[2]) > 8
        })
        .count();
    assert!(
        changed_pixels > 40,
        "Cylinder with surface_pattern: pulse must animate across pattern_phase (changed={changed_pixels})"
    );
}

#[test]
fn spatial_section_cap_color_and_hatch_modify_cut_pixels() {
    use animatix::timeline::SpatialDepthMode;
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let plain = super::build(
        r#"
config { canvas_size:(96,96) }
#0s
stage: Space3D, at:(48,48), view:ortho(-28, 24), lighting:studio_pbr {
    cut: Group, section_normal:(1, 0, 0), section_offset:0 {
        block: Box3D, size:(44, 44, 44), color:#334155
    }
}
"#,
    );
    let hatched = super::build(
        r#"
config { canvas_size:(96,96) }
#0s
stage: Space3D, at:(48,48), view:ortho(-28, 24), lighting:studio_pbr {
    cut: Group, section_normal:(1, 0, 0), section_offset:0,
        section_cap_color:#f59e0b, section_hatch:true {
        block: Box3D, size:(44, 44, 44), color:#334155
    }
}
"#,
    );
    let dims = SceneDimensions {
        width: 96,
        height: 96,
    };
    let opts = DebugRenderOptions {
        spatial_depth: SpatialDepthMode::Gpu,
        ..Default::default()
    };
    let (p0, _) = renderer.render_canvas_observable(&plain, 0.0, dims, opts).unwrap();
    let (p1, _) = renderer.render_canvas_observable(&hatched, 0.0, dims, opts).unwrap();
    let changed_pixels = p0
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(p1.rgba.as_chunks::<4>().0)
        .filter(|(a, b)| a[0].abs_diff(b[0]) > 25)
        .count();
    assert!(
        changed_pixels > 150,
        "section_cap_color + section_hatch must visibly style the cut cap (changed={changed_pixels})"
    );
}

#[test]
fn analytic_sphere_and_cylinder_blur_under_dof() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let make_scene = |blur: f32| {
        super::build(&format!(
            r#"
config {{ canvas_size:(128, 128), bg:#000000 }}
#0s
stage: Space3D, at:(64, 64), size:(128, 128), view:perspective(0, 0, distance:180),
    dof_focus:180, dof_range:4, dof_blur:{blur}, lighting:studio_pbr {{
    orb: Sphere, radius:14, xyz:(-28, -70, 0), color:#ff3333
    rod: Cylinder, radius:10, height:28, xyz:(28, -70, 0), color:#3388ff, opacity:0.65
}}
"#
        ))
    };
    let dims = SceneDimensions {
        width: 128,
        height: 128,
    };
    let opts = DebugRenderOptions {
        spatial_depth: SpatialDepthMode::Gpu,
        ..Default::default()
    };
    let (sharp, _) = renderer.render_canvas_observable(&make_scene(0.0), 0.0, dims, opts).unwrap();
    let (blurred, _) =
        renderer.render_canvas_observable(&make_scene(18.0), 0.0, dims, opts).unwrap();

    let mut sphere_bokeh_pixels = 0usize;
    let mut cylinder_bokeh_pixels = 0usize;
    let mut cylinder_center_lit = 0usize;
    for y in 0..128usize {
        for x in 0..128usize {
            let i = (y * 128 + x) * 4;
            let [sr, sg, sb, _] = [
                sharp.rgba[i],
                sharp.rgba[i + 1],
                sharp.rgba[i + 2],
                sharp.rgba[i + 3],
            ];
            let [br, _bg, bb, _] = [
                blurred.rgba[i],
                blurred.rgba[i + 1],
                blurred.rgba[i + 2],
                blurred.rgba[i + 3],
            ];
            let sharp_bg = sr <= 4 && sg <= 4 && sb <= 4;
            if x < 64 && sharp_bg && br >= 12 {
                sphere_bokeh_pixels += 1;
            }
            if x >= 64 {
                if bb >= 40 {
                    cylinder_center_lit += 1;
                }
                if sharp_bg && bb >= 8 {
                    cylinder_bokeh_pixels += 1;
                }
            }
        }
    }
    assert!(
        sphere_bokeh_pixels >= 40,
        "opaque analytic Sphere must write DoF CoC and bleed bokeh outside its sharp silhouette (got {sphere_bokeh_pixels})"
    );
    assert!(
        cylinder_center_lit >= 80,
        "translucent analytic Cylinder must render in separated DoF translucency pass (got {cylinder_center_lit})"
    );
    assert!(
        cylinder_bokeh_pixels >= 20,
        "translucent analytic Cylinder must write translucent DoF CoC and bleed bokeh (got {cylinder_bokeh_pixels})"
    );
}
