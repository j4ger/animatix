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
