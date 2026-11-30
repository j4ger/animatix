//! CPU frame encoding for spatial geometry, plus a small ordinary-2D control.
//!
//! Inputs are frozen under `fixtures/spatial-native/`; parse/build is outside
//! Criterion's timed loop. Each iteration uses a different camera time so the
//! Space3D scenarios exercise projection/mesh collection instead of only the
//! whole-frame static-scene reuse path.

use animatix::timeline::{
    DebugRenderOptions, SceneDimensions, SpatialDepthMode, SpatialHitMode, Timeline,
};
use criterion::{BenchmarkGroup, Criterion, black_box, measurement::WallTime};

const DIMS: SceneDimensions = SceneDimensions {
    width: 480,
    height: 270,
};
const SAMPLES: usize = 64;

fn evaluate_timeline(timeline: &Timeline, counter: &mut u64, options: DebugRenderOptions) {
    let time = (*counter % SAMPLES as u64) as f64 / 8.0;
    *counter += 1;
    let mut filter_backend = None;
    black_box(timeline.evaluate_with_debug(black_box(time), DIMS, options, &mut filter_backend));
}

fn bench_scene(group: &mut BenchmarkGroup<'_, WallTime>, id: &str, source: &str) {
    bench_options(group, id, source, DebugRenderOptions::default());
}

fn bench_options(
    group: &mut BenchmarkGroup<'_, WallTime>,
    id: &str,
    source: &str,
    options: DebugRenderOptions,
) {
    // Validate the frozen fixture before timing; warnings/hints do not affect
    // the measurement, while parser or build errors must fail the benchmark.
    let (ast, parse_diagnostics) = animatix_syntax::parser::parse_source(source);
    assert!(
        parse_diagnostics.is_empty(),
        "spatial fixture parse failed for {id}: {parse_diagnostics:?}"
    );
    let report = Timeline::build_with_diagnostics(
        &ast.expect("parser returned no AST for spatial fixture"),
        &Default::default(),
    );
    let errors: Vec<_> = report.diagnostics.iter().filter(|d| d.is_error()).collect();
    assert!(errors.is_empty(), "spatial fixture build failed for {id}: {errors:?}");
    let timeline = report.output;
    let mut counter = 0;
    group.bench_function(id, |b| {
        b.iter(|| evaluate_timeline(&timeline, &mut counter, options));
    });
}

pub(crate) fn bench_spatial_native(c: &mut Criterion) {
    let mut group = c.benchmark_group("spatial_native_cpu");
    bench_scene(
        &mut group,
        "ordinary_2d_control_32",
        include_str!("fixtures/spatial-native/ordinary_2d.amx"),
    );
    bench_scene(
        &mut group,
        "space3d_solids_camera_orbit",
        include_str!("fixtures/spatial-native/space3d_solids.amx"),
    );
    bench_scene(
        &mut group,
        "tube_parametric_uncut",
        include_str!("fixtures/spatial-native/tube_parametric_uncut.amx"),
    );
    bench_scene(
        &mut group,
        "tube_parametric_reveal",
        include_str!("fixtures/spatial-native/tube_parametric_reveal.amx"),
    );
    bench_scene(
        &mut group,
        "surfaceplot_torus_parametric_17",
        include_str!("fixtures/spatial-native/surfaceplot_torus_parametric.amx"),
    );
    bench_scene(
        &mut group,
        "section_off_solids_camera_orbit",
        include_str!("fixtures/spatial-native/section_off.amx"),
    );
    bench_scene(
        &mut group,
        "section_on_solids_camera_orbit",
        include_str!("fixtures/spatial-native/section_on.amx"),
    );
    bench_scene(
        &mut group,
        "hidden_stroke_off_occluded_model_line",
        include_str!("fixtures/spatial-native/hidden_stroke_off.amx"),
    );
    bench_scene(
        &mut group,
        "hidden_stroke_on_occluded_model_line",
        include_str!("fixtures/spatial-native/hidden_stroke_on.amx"),
    );
    let gpu = DebugRenderOptions {
        spatial_depth: SpatialDepthMode::Gpu,
        ..Default::default()
    };
    let tube = include_str!("fixtures/spatial-native/tube_parametric_uncut.amx");
    for (id, source) in [
        ("tube_gpu_encode", tube),
        (
            "tube_section_keep_gpu_encode",
            include_str!("fixtures/spatial-native/tube_section_keep.amx"),
        ),
        (
            "tube_animated_gpu_encode",
            include_str!("fixtures/spatial-native/tube_parametric_animated.amx"),
        ),
        (
            "hidden_stroke_gpu_hybrid",
            include_str!("fixtures/spatial-native/hidden_stroke_on.amx"),
        ),
    ] {
        bench_options(&mut group, id, source, gpu);
    }
    bench_options(
        &mut group,
        "tube_paint_and_pick",
        tube,
        DebugRenderOptions {
            compute_hit_regions: true,
            ..Default::default()
        },
    );
    bench_options(
        &mut group,
        "tube_point_pick",
        tube,
        DebugRenderOptions {
            compute_hit_regions: true,
            spatial_hits: SpatialHitMode::Pixel([240, 142]),
            ..Default::default()
        },
    );
    bench_options(
        &mut group,
        "tube_marquee_coverage",
        tube,
        DebugRenderOptions {
            compute_hit_regions: true,
            spatial_hits: SpatialHitMode::Coverage,
            ..Default::default()
        },
    );
    group.finish();
}
