//! Criterion benchmark group for the strict static-typed compiler + 8-byte Dual-Rail VM
//! (`exec_scalar` vs `exec_batch4` on 1D Fourier, 2D scalar field, 2D vector field, and
//! in-place `evolve` step integration).

use animatix::timeline::vm_bench::CompiledVmBench;
use criterion::{Criterion, black_box};

fn linspace(start: f64, end: f64, n: usize) -> Vec<f64> {
    if n <= 1 {
        return vec![start];
    }
    let step = (end - start) / (n - 1) as f64;
    (0..n).map(|i| start + i as f64 * step).collect()
}

pub(crate) fn bench_compiler_vm(c: &mut Criterion) {
    let mut group = c.benchmark_group("compiler_vm");

    // 1. 1D Fourier (12 terms) across 256 samples
    let fourier = CompiledVmBench::fourier_1d_12_terms();
    let xs_1d = linspace(-std::f64::consts::PI, std::f64::consts::PI, 256);
    assert!(
        (fourier.eval_1d_scalar(&xs_1d) - fourier.eval_1d_batch4(&xs_1d)).abs() < 1e-12,
        "1D Fourier scalar vs batch4 mismatch"
    );
    group.bench_function("fourier_1d_12terms/exec_scalar", |b| {
        b.iter(|| black_box(fourier.eval_1d_scalar(black_box(&xs_1d))))
    });
    group.bench_function("fourier_1d_12terms/exec_batch4", |b| {
        b.iter(|| black_box(fourier.eval_1d_batch4(black_box(&xs_1d))))
    });

    // 2. 2D scalar field (64x64 = 4,096 samples)
    let scalar_2d = CompiledVmBench::scalar_field_2d();
    let xs_64 = linspace(-4.0, 4.0, 64);
    let ys_64 = linspace(-4.0, 4.0, 64);
    assert!(
        (scalar_2d.eval_2d_scalar_grid(&xs_64, &ys_64)
            - scalar_2d.eval_2d_scalar_grid_batch4(&xs_64, &ys_64))
        .abs()
            < 1e-10,
        "2D scalar field scalar vs batch4 mismatch"
    );
    group.bench_function("scalar_field_2d_64x64/exec_scalar", |b| {
        b.iter(|| black_box(scalar_2d.eval_2d_scalar_grid(black_box(&xs_64), black_box(&ys_64))))
    });
    group.bench_function("scalar_field_2d_64x64/exec_batch4", |b| {
        b.iter(|| {
            black_box(scalar_2d.eval_2d_scalar_grid_batch4(black_box(&xs_64), black_box(&ys_64)))
        })
    });

    // 3. 2D vector field (24x24 = 576 samples)
    let vec_2d = CompiledVmBench::vector_field_2d();
    let xs_24 = linspace(-3.0, 3.0, 24);
    let ys_24 = linspace(-3.0, 3.0, 24);
    let vs = vec_2d.eval_2d_vector_grid(&xs_24, &ys_24);
    let vb = vec_2d.eval_2d_vector_grid_batch4(&xs_24, &ys_24);
    assert!(
        (vs[0] - vb[0]).abs() < 1e-10 && (vs[1] - vb[1]).abs() < 1e-10,
        "2D vector field scalar vs batch4 mismatch"
    );
    group.bench_function("vector_field_2d_24x24/exec_scalar", |b| {
        b.iter(|| black_box(vec_2d.eval_2d_vector_grid(black_box(&xs_24), black_box(&ys_24))))
    });
    group.bench_function("vector_field_2d_24x24/exec_batch4", |b| {
        b.iter(|| {
            black_box(vec_2d.eval_2d_vector_grid_batch4(black_box(&xs_24), black_box(&ys_24)))
        })
    });

    // 4. Stateful `evolve` step integration (10,000 in-place steps)
    let evolve = CompiledVmBench::evolve_orbital_step();
    group.bench_function("evolve_step_integration/10k_steps", |b| {
        b.iter(|| black_box(evolve.run_evolve_steps(black_box(10_000), black_box(1.0 / 1000.0))))
    });

    group.finish();
}
