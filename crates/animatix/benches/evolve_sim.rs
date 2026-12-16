use std::collections::HashMap;
use std::sync::Arc;

use animatix::timeline::{
    BuildOptions, DebugRenderOptions, EvolveBakeCache, SceneDimensions, SpatialDepthMode, Timeline,
};
use criterion::{Criterion, black_box};

use crate::common;

const THREE_BODY_3D_SRC: &str = r#"
config { canvas: (1280, 720), duration: 7.0 }

evolve [duration: 7s, dt: 1/480, sample_rate: 60] {
  pub state p1 = (1.0, 0.0, 0.42)
  pub state p2 = (-0.5, 0.866, -0.42)
  pub state p3 = (-0.5, -0.866, 0.0)
  state v1 = (0.0, 0.58, -0.48)
  state v2 = (-0.50, -0.29, 0.36)
  state v3 = (0.50, -0.29, 0.12)

  let q1 = prev(p1)
  let q2 = prev(p2)
  let q3 = prev(p3)

  let d12 = q2 - q1
  let d13 = q3 - q1
  let d23 = q3 - q2

  let r2_12 = d12.x * d12.x + d12.y * d12.y + d12.z * d12.z + 0.05
  let r2_13 = d13.x * d13.x + d13.y * d13.y + d13.z * d13.z + 0.05
  let r2_23 = d23.x * d23.x + d23.y * d23.y + d23.z * d23.z + 0.05

  let f12 = d12 * (2.0 / (r2_12 * sqrt(r2_12)))
  let f13 = d13 * (2.0 / (r2_13 * sqrt(r2_13)))
  let f23 = d23 * (2.0 / (r2_23 * sqrt(r2_23)))

  v1 += (f12 + f13) * dt
  v2 += (-f12 + f23) * dt
  v3 += (-f13 - f23) * dt

  p1 += v1 * dt
  p2 += v2 * dt
  p3 += v3 * dt
}

#0s
  sim3d: Space3D, at: (640, 360), view: perspective(32, 24, 920) {
    b1: Sphere, xyz: (0, 0, 0), radius: 16, color: #38bdf8
    b2: Sphere, xyz: (0, 0, 0), radius: 16, color: #f59e0b
    b3: Sphere, xyz: (0, 0, 0), radius: 16, color: #c084fc
  }

always {
  sim3d.b1.xyz = (p1.x * 150, p1.y * 150, p1.z * 145)
  sim3d.b2.xyz = (p2.x * 150, p2.y * 150, p2.z * 145)
  sim3d.b3.xyz = (p3.x * 150, p3.y * 150, p3.z * 145)
}
"#;

const STRESS_100K_SRC: &str = r#"
config { canvas: (1280, 720), duration: 10.0 }

evolve [duration: 10s, dt: 1/10000, sample_rate: 60] {
  pub state x = 1.2
  pub state y = -0.4
  state vx = 0.0
  state vy = 0.8

  let r2 = x * x + y * y + 0.1
  let inv = 1.0 / sqrt(r2)
  let ax = -4.0 * x * inv - 0.05 * vx + 0.2 * sin(t * 2.0)
  let ay = -4.0 * y * inv - 0.05 * vy + 0.2 * cos(t * 2.0)

  vx += ax * dt
  vy += ay * dt
  x += vx * dt
  y += vy * dt

  if y < -1.5 {
    y = -1.5
    vy = abs(vy) * 0.85
  }
}

#0s
  dot: Circle(10), at: (640, 360), color: #38bdf8
"#;

const COUPLED_CHAIN_SRC: &str = r#"
config { canvas: (1280, 720), duration: 5.0 }

evolve [duration: 5s, dt: 1/2000, sample_rate: 60] {
  pub state a = 1.0
  state va = 0.0
  va += (-9.0 * a - 0.1 * va) * dt
  a += va * dt
}

evolve [duration: 5s, dt: 1/2000, sample_rate: 60] {
  pub state b = 0.0
  state vb = 0.0
  vb += (6.0 * (a - b) - 0.2 * vb) * dt
  b += vb * dt
}

evolve [duration: 5s, dt: 1/2000, sample_rate: 60] {
  pub state c = 0.0
  state vc = 0.0
  vc += (6.0 * (b - c) - 0.2 * vc) * dt
  c += vc * dt
}

evolve [duration: 5s, dt: 1/2000, sample_rate: 60] {
  pub state d = 0.0
  state vd = 0.0
  vd += (6.0 * (c - d) - 0.2 * vd) * dt
  d += vd * dt
}

#0s
  dot: Circle(10), at: (640, 360), color: #38bdf8
"#;

const INDEPENDENT_4BLOCKS_SRC: &str = r#"
config { canvas: (1280, 720), duration: 5.0 }

evolve [duration: 5s, dt: 1/5000, sample_rate: 60] {
  pub state s1 = 1.0
  state v1 = 0.0
  v1 += (-12.0 * sin(s1) - 0.08 * v1) * dt
  s1 += v1 * dt
}

evolve [duration: 5s, dt: 1/5000, sample_rate: 60] {
  pub state s2 = 1.3
  state v2 = 0.0
  v2 += (-11.0 * sin(s2) - 0.08 * v2) * dt
  s2 += v2 * dt
}

evolve [duration: 5s, dt: 1/5000, sample_rate: 60] {
  pub state s3 = 1.6
  state v3 = 0.0
  v3 += (-10.0 * sin(s3) - 0.08 * v3) * dt
  s3 += v3 * dt
}

evolve [duration: 5s, dt: 1/5000, sample_rate: 60] {
  pub state s4 = 1.9
  state v4 = 0.0
  v4 += (-9.0 * sin(s4) - 0.08 * v4) * dt
  s4 += v4 * dt
}

#0s
  dot: Circle(10), at: (640, 360), color: #38bdf8
"#;

pub(crate) fn bench_evolve_simulation(c: &mut Criterion) {
    let dims = SceneDimensions {
        width: 1280,
        height: 720,
    };

    c.bench_function("evolve__bake__three_body_3d_3360steps", |b| {
        b.iter(|| black_box(common::parse_timeline(black_box(THREE_BODY_3D_SRC))))
    });

    c.bench_function("evolve__bake__stress_100k_steps", |b| {
        b.iter(|| black_box(common::parse_timeline(black_box(STRESS_100K_SRC))))
    });

    c.bench_function("evolve__bake__coupled_chain_4blocks", |b| {
        b.iter(|| black_box(common::parse_timeline(black_box(COUPLED_CHAIN_SRC))))
    });

    c.bench_function("evolve__bake__independent_4blocks", |b| {
        b.iter(|| black_box(common::parse_timeline(black_box(INDEPENDENT_4BLOCKS_SRC))))
    });

    // Warm rebuild of the 100k-step scene with a populated EvolveBakeCache.
    let stress_cache = Arc::new(EvolveBakeCache::default());
    let (stress_ast_opt, stress_errs) = animatix_syntax::parser::parse_source(STRESS_100K_SRC);
    assert!(stress_errs.is_empty(), "parse errors: {stress_errs:?}");
    let stress_ast = stress_ast_opt.expect("parsed stress fixture");
    let empty_ns = HashMap::new();
    let _warm = Timeline::build_with_options(
        &stress_ast,
        &empty_ns,
        BuildOptions::default().with_evolve_bake_cache(Arc::clone(&stress_cache)),
    );
    c.bench_function("evolve__bake__stress_100k_cache_hit", |b| {
        b.iter(|| {
            let (stmts, _) = animatix_syntax::parser::parse_source(black_box(STRESS_100K_SRC));
            let report = Timeline::build_with_options(
                &stmts.expect("parse error in bench fixture"),
                &empty_ns,
                BuildOptions::default().with_evolve_bake_cache(Arc::clone(&stress_cache)),
            );
            black_box(report.output)
        })
    });

    let three_body_tl = common::parse_timeline(THREE_BODY_3D_SRC);
    c.bench_function("evolve__eval__three_body_3d_60frames", |b| {
        b.iter(|| {
            for i in 0..60 {
                let t = i as f64 / 60.0;
                black_box(three_body_tl.evaluate(black_box(t), dims));
            }
        })
    });

    let gpu_opts = DebugRenderOptions {
        spatial_depth: SpatialDepthMode::Gpu,
        ..Default::default()
    };
    c.bench_function("evolve__eval__three_body_3d_60frames_gpu_spatial", |b| {
        b.iter(|| {
            let mut filter_backend = None;
            for i in 0..60 {
                let t = i as f64 / 60.0;
                black_box(three_body_tl.evaluate_with_debug(
                    black_box(t),
                    dims,
                    gpu_opts,
                    &mut filter_backend,
                ));
            }
        })
    });
}
