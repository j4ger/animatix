//! ECS storage allocation driver: build and clone footprint of a mixed scene.
//!
//! `alloc_driver.rs` measures the steady-state evaluate loop. This driver
//! measures the other half of the storage story: how many live and total
//! blocks/bytes a corpus-like mixed scene retains at build, and how much a
//! `Timeline::clone` allocates. dhat is installed *after* a small warm-up scene
//! so font/database setup stays out of the capture.
//!
//! Usage:
//!
//! ```text
//! RUSTFLAGS="-C force-frame-pointers=yes" \
//!     cargo build --profile profiling --example ecs_alloc_driver -p animatix
//! target/profiling/examples/ecs_alloc_driver
//! # ECS_ALLOC_ACTORS overrides the default 200-actor measured scene
//! # inspect dhat-heap.json with the dhat viewer
//! # (https://nnethercote.github.io/dh_html/dh_view.html)
//! ```
//!
//! Frame pointers keep the backtraces resolvable in an optimized build; run
//! the build inside `nix develop` (FFmpeg/bindgen shell) so the workspace
//! resolves consistently.

#[global_allocator]
static ALLOC: dhat::Alloc = dhat::Alloc;

#[path = "common/mixed_scene.rs"]
mod mixed;

fn main() {
    let actors: usize = std::env::var("ECS_ALLOC_ACTORS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(200);

    // Warm the font database and text caches before the profiler exists.
    let warm = mixed::build(70);
    for i in 0..4 {
        std::hint::black_box(warm.evaluate(mixed::frame_time(i), mixed::DIMS));
    }
    drop(warm);

    let profiler = dhat::Profiler::builder().file_name("dhat-heap.json").build();

    let before_build = dhat::HeapStats::get();
    let timeline = mixed::build(actors);
    let after_build = dhat::HeapStats::get();

    let before_clone = dhat::HeapStats::get();
    let clone = timeline.clone();
    let after_clone = dhat::HeapStats::get();

    // Drop before printing so the report's own allocations are not captured.
    drop(profiler);

    report("build", actors, &before_build, &after_build);
    report("clone", actors, &before_clone, &after_clone);

    std::hint::black_box(&timeline);
    std::hint::black_box(&clone);
    println!("wrote dhat-heap.json (site-level ranking; viewer link in the doc comment)");
}

fn report(window: &str, actors: usize, start: &dhat::HeapStats, end: &dhat::HeapStats) {
    println!("{window} window ({actors} actors):");
    println!("  live blocks:  {:>12}", end.curr_blocks.saturating_sub(start.curr_blocks));
    println!("  live bytes:   {:>12}", end.curr_bytes.saturating_sub(start.curr_bytes));
    println!("  total blocks: {:>12}", end.total_blocks.saturating_sub(start.total_blocks));
    println!("  total bytes:  {:>12}", end.total_bytes.saturating_sub(start.total_bytes));
    // Peak is cumulative across the profiler's lifetime, not per window.
    println!("  peak bytes:   {:>12}", end.max_bytes);
}
