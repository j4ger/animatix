//! CPU evaluation of identical animated plots with their graph inside or outside the viewport.
mod common;

use animatix::timeline::{SceneDimensions, Timeline};
use criterion::{BenchmarkId, Criterion, black_box, criterion_group, criterion_main};

fn curves(kind: &str, function: &str, center_x: usize) -> Timeline {
    let mut scene = format!(
        "config {{ canvas_size: (960, 540) }}\n#0s\n g: Graph, at: ({center_x}, 270), \
         size: (640, 360), padding: 0, x_domain: (-4, 4), y_domain: (-2, 2) {{\n"
    );
    for i in 0..64 {
        scene.push_str(&format!(
            " c{i}: PlotCurve, kind: \"{kind}\", func: (u) => {function}, t_domain: (-4, 4)\n"
        ));
    }
    scene.push_str("}\n");
    common::parse_timeline(&scene)
}

fn plot_visibility(c: &mut Criterion) {
    let mut group = c.benchmark_group("plot_visibility_64");
    for (kind, function) in [
        ("cartesian", "sin(u + t)"),
        ("parametric", "(u, sin(u + t))"),
    ] {
        for (name, x) in [("visible", 480), ("offscreen", 3000)] {
            let timeline = curves(kind, function, x);
            let dims = SceneDimensions {
                width: 960,
                height: 540,
            };
            group.bench_function(BenchmarkId::new(kind, name), |b| {
                let mut frame = 0;
                b.iter(|| {
                    frame = (frame + 1) % 120;
                    black_box(timeline.evaluate(f64::from(frame) / 60., dims))
                });
            });
        }
    }
    group.finish();
}

criterion_group!(benches, plot_visibility);
criterion_main!(benches);
