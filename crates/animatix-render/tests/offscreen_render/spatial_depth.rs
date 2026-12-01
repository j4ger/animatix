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
stage: Space3D, at:(80,53), view:"iso" {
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
        assert!(rgb_error < u64::from(dims.width * dims.height) * 3 / 4, "{time}s: {rgb_error}");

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
    assert_eq!(masks[0], masks[1]);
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

#[cfg(feature = "video")]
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
