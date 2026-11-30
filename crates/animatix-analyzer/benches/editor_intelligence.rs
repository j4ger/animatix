//! Editor-intelligence cost: the per-keystroke analyzer path.
//!
//! The GUI re-runs [`Analyzer::update`] on every text change (see
//! `animatix-gui/src/editor.rs`, `replace_text` and the cell-edit path) and
//! calls [`Analyzer::diagnostics`] per frame, so both sit on the authoring
//! latency path. Neither the engine benchmark suite nor `perf-bench.sh`
//! covered them: every bench in the workspace lives in `animatix`, and the
//! engine deliberately does not depend on this crate (the layering is
//! one-way), so analyzer cost was invisible to the regression guard.
//!
//! Inputs are real files, matching the `full_pipeline` bench's practice, so
//! the numbers reflect content the editor actually opens rather than a
//! synthetic shape that may flatter the parser.

use std::path::{Path, PathBuf};

use animatix_analyzer::{Analyzer, LintConfig};
use criterion::{Criterion, criterion_group, criterion_main};

/// One benchmark input: a label and the file's source.
struct Sample {
    label: &'static str,
    source: String,
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Fixed real-content workloads, smallest to largest.
fn samples() -> Vec<Sample> {
    [
        ("small", "crates/animatix/benches/fixtures/amx/basics/00_hello.amx"),
        ("medium", "crates/animatix/benches/fixtures/amx/projects/fft_explain.amx"),
        ("large", "crates/animatix/benches/fixtures/amx/gallery/dashboard_story.amx"),
    ]
    .into_iter()
    .map(|(label, relative)| Sample {
        label,
        source: std::fs::read_to_string(repo_root().join(relative))
            .unwrap_or_else(|error| panic!("cannot read {relative}: {error}")),
    })
    .collect()
}

/// A source that differs from `source`, simulating a keystroke.
///
/// `Analyzer::update` returns early when the text is unchanged, so a bench
/// that reused one string would measure the early-out instead of a rebuild.
fn edited(source: &str, index: usize) -> String {
    format!("{source}\n// keystroke {index}\n")
}

fn bench_update(c: &mut Criterion) {
    let samples = samples();
    let mut group = c.benchmark_group("analyzer_update");

    for sample in &samples {
        let mut analyzer = Analyzer::new(&sample.source);
        let mut counter = 0usize;
        group.bench_function(sample.label, |b| {
            b.iter(|| {
                counter += 1;
                let text = edited(&sample.source, counter);
                analyzer.update(&text);
                std::hint::black_box(analyzer.parse_errors().len())
            })
        });
    }
    group.finish();
}

fn bench_diagnostics(c: &mut Criterion) {
    let samples = samples();
    let mut group = c.benchmark_group("analyzer_diagnostics");

    for sample in &samples {
        let analyzer = Analyzer::new(&sample.source);
        group.bench_function(sample.label, |b| {
            b.iter(|| std::hint::black_box(analyzer.diagnostics()))
        });
    }
    group.finish();
}

/// Diagnostics through the lint-config entry point, which is what the CLI and
/// the GUI's inline-comment lint suppression both use.
fn bench_diagnostics_with_lint_config(c: &mut Criterion) {
    let samples = samples();
    let config = LintConfig::default();
    let mut group = c.benchmark_group("analyzer_diagnostics_configured");

    for sample in &samples {
        let analyzer = Analyzer::new(&sample.source);
        group.bench_function(sample.label, |b| {
            b.iter(|| std::hint::black_box(analyzer.diagnostics_with_config(&config)))
        });
    }
    group.finish();
}

fn bench_spatial_completion(c: &mut Criterion) {
    let mut source = "#0s\n".to_owned();
    for id in 0..64 {
        use std::fmt::Write;
        writeln!(source, "stage{id}: Space3D {{ g{id}: Group }}").unwrap();
    }
    source.push_str("#1s\ng63.rotate_deg = (0,0,0)\n");
    let analyzer = Analyzer::new(&source);
    let line = source.lines().count() - 1;
    let mut group = c.benchmark_group("analyzer_spatial_completion");
    for (label, column) in [("receiver", 4), ("prefix", 6)] {
        group.bench_function(label, |b| {
            b.iter(|| std::hint::black_box(analyzer.completions_at(line, column)))
        });
    }
    group.finish();
}

criterion_group!(
    benches,
    bench_update,
    bench_diagnostics,
    bench_diagnostics_with_lint_config,
    bench_spatial_completion
);
criterion_main!(benches);
