//! Timeline storage footprint: build, parse+build, clone, evaluate and cache
//! invalidation over the shared mixed-scene fixture.
//!
//! `benches/build_time.rs` builds four actors and `scaling.rs` measures
//! evaluation, so neither sees the storage/build cost of a large mixed scene.
//! These rows fill that gap. `storage/clone` is the clone footprint exposed to
//! `Timeline: Clone`, and `storage/mutate/1000` guards the epoch-keyed memo
//! invalidation path (one `world_mut` drops the frame cache and bumps the shape
//! epoch).

use std::hint::black_box;

use animatix::timeline::Timeline;
use criterion::{BenchmarkId, Criterion};

use crate::common;

#[path = "../examples/common/mixed_scene.rs"]
mod mixed_scene;

const SIZES: [usize; 3] = [70, 200, 1000];

pub(crate) fn bench_storage(c: &mut Criterion) {
    bench_build_only(c);
    bench_parse_and_build(c);
    bench_clone(c);
    bench_evaluate(c);
    bench_mutate(c);
}

fn prepared_stmts(size: usize) -> Vec<animatix_syntax::ast::Stmt> {
    let source = mixed_scene::source(size);
    let (stmts, errors) = animatix_syntax::parser::parse_source(&source);
    assert!(errors.is_empty(), "storage fixture failed to parse: {errors:?}");
    stmts.expect("storage fixture produced no AST")
}

fn bench_build_only(c: &mut Criterion) {
    let mut group = c.benchmark_group("storage/build_only");
    for size in SIZES {
        let stmts = prepared_stmts(size);
        group.bench_with_input(BenchmarkId::from_parameter(size), &stmts, |b, stmts| {
            b.iter(|| black_box(Timeline::build(stmts)))
        });
    }
    group.finish();
}

fn bench_parse_and_build(c: &mut Criterion) {
    let mut group = c.benchmark_group("storage/parse_and_build");
    for size in SIZES {
        let source = mixed_scene::source(size);
        group.bench_with_input(BenchmarkId::from_parameter(size), &source, |b, source| {
            b.iter(|| black_box(common::parse_timeline(source)))
        });
    }
    group.finish();
}

fn bench_clone(c: &mut Criterion) {
    let mut group = c.benchmark_group("storage/clone");
    for size in SIZES {
        let timeline = mixed_scene::build(size);
        group.bench_with_input(BenchmarkId::from_parameter(size), &timeline, |b, timeline| {
            b.iter(|| black_box(timeline.clone()))
        });
    }
    group.finish();
}

fn bench_evaluate(c: &mut Criterion) {
    let mut group = c.benchmark_group("storage/evaluate");
    for size in SIZES {
        let timeline = mixed_scene::build(size);
        group.bench_with_input(BenchmarkId::from_parameter(size), &timeline, |b, timeline| {
            b.iter(|| black_box(timeline.evaluate(0.5, mixed_scene::DIMS)))
        });
    }
    group.finish();
}

fn bench_mutate(c: &mut Criterion) {
    let mut group = c.benchmark_group("storage/mutate");
    let mut timeline = mixed_scene::build(1000);
    group.bench_function(BenchmarkId::from_parameter(1000), |b| {
        b.iter(|| {
            let _ = black_box(timeline.world_mut());
        })
    });
    group.finish();
}
