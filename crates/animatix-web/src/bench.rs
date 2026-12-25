//! Pure-Rust host/WASM micro-benchmark entrypoints for `wasm32` A/B timing.
//!
//! Compiled only under `#[cfg(any(test, feature = "wasm-bench"))]` so the
//! default shipping Wasm bundle incurs zero extra code size.

use std::cell::RefCell;
use std::fmt::Write as _;
use std::sync::Arc;

use animatix::composition::BuildTarget;
use animatix::renderer::text::FontContext;
use animatix::timeline::{BuildQuality, DebugRenderOptions, SceneDimensions, Timeline};

use crate::host::build_document;

const BAR_RACE_FIXTURE: &str = r#"
config { theme: "studio", appearance: dark, canvas: (960, 540), duration: 8 }
let smooth = (u) => u^2 * (3 - 2 * u)
let soft_gt = (a, b) => 1 / (1 + exp(-(a - b) * 2.0))
let tracks = {
  {62, 74, 86, 98, 112},
  {38, 56, 78, 96, 108},
  {14, 30, 58, 92, 124},
  {34, 48, 62, 74, 86},
  {54, 58, 61, 64, 68},
  {28, 36, 44, 52, 59},
  {6, 12, 26, 48, 72}
}
fn sample5(u: Num, k) -> Num {
  let s = clamp(u, 0, 1) * 4
  k[0]
    + (k[1] - k[0]) * smooth(clamp(s, 0, 1))
    + (k[2] - k[1]) * smooth(clamp(s - 1, 0, 1))
    + (k[3] - k[2]) * smooth(clamp(s - 2, 0, 1))
    + (k[4] - k[3]) * smooth(clamp(s - 3, 0, 1))
}
let all_vals = (u) => list_map(tracks, (k) => sample5(u, k))
let max_of = (vals) => list_max(vals) * 1.06
let rank_of = (vals, vi) => sum(list_map(vals, (v) => soft_gt(v, vi))) - 0.5
#0s
  for i in range(0, 7) {
    bar[i]: Rect((120, 34)), at: (212, 128 + i * 52), corner_radius: 6
    dot[i]: Circle, radius: 8, at: (340, 128 + i * 52)
    always {
      let u = clamp((t - 0.4) / 6.8, 0, 1)
      let vals = all_vals(u)
      let v = vals[i]
      let y = 128 + rank_of(vals, v) * 52
      let w = max(24, (v / max_of(vals)) * 620)
      bar[i].size = (w, 34)
      bar[i].at = (152 + w * 0.5, y)
      dot[i].at = (152 + w + 16, y)
    }
  }
"#;

const FALLOFF_DUPLICATOR_FIXTURE: &str = r#"
config { theme: "studio", appearance: dark, canvas: (960, 540), duration: 6 }
#0s
  for idx in range(0, 180) {
    let col = idx % 18
    let row = floor(idx / 18)
    let gx = 105 + col * 44
    let gy = 90 + row * 40
    cell[idx]: Rect((26, 26)), at: (gx, gy), corner_radius: 5
    always {
      let fx = 480 + cos(t * 1.6) * 260
      let fy = 270 + sin(t * 2.1) * 140
      let dist = hypot(gx - fx, gy - fy)
      let w = clamp(1.0 - dist / 240.0, 0.0, 1.0)
      let s = 14.0 + w * 24.0
      cell[idx].size = (s, s)
      cell[idx].rotation = w * 0.78
      cell[idx].opacity = 0.25 + w * 0.75
    }
  }
"#;

thread_local! {
    static ACTIVE_BENCH_TIMELINE: RefCell<Option<(u32, Timeline)>> = const { RefCell::new(None) };
}

fn synthetic_plain_rects(count: usize) -> String {
    let mut src = String::with_capacity(count * 96 + 96);
    src.push_str("config { canvas: (1280, 720), duration: 4 }\n#0s\n");
    for i in 0..count {
        let col = i % 40;
        let row = i / 40;
        let x = 32 + col * 31;
        let y = 36 + row * 26;
        let _ = writeln!(src, "  r_{i}: Rect((22, 18)), at: ({x}, {y}), corner_radius: 3");
    }
    src
}

fn fixture_source(fixture_id: u32) -> Option<std::borrow::Cow<'static, str>> {
    match fixture_id {
        0 => Some(std::borrow::Cow::Borrowed(BAR_RACE_FIXTURE)),
        1 => Some(std::borrow::Cow::Borrowed(FALLOFF_DUPLICATOR_FIXTURE)),
        2 => Some(std::borrow::Cow::Owned(synthetic_plain_rects(1000))),
        _ => None,
    }
}

/// Build `fixture_id` (`0` = bar_chart_race, `1` = falloff_duplicator,
/// `2` = plain_rects_1000), cache it for subsequent frame evaluation, and
/// return the compiled entity count (`< 0.0` on error).
#[unsafe(no_mangle)]
pub extern "C" fn animatix_wasm_bench_build(fixture_id: u32) -> f64 {
    let Some(source) = fixture_source(fixture_id) else {
        return -1.0;
    };
    let built = build_document(&source, Arc::new(FontContext::empty()), BuildQuality::Production);
    let Some(BuildTarget::SingleScene(timeline)) = built.target else {
        return -2.0;
    };
    let entities = timeline.tracks().len() as f64;
    ACTIVE_BENCH_TIMELINE.with(|slot| {
        *slot.borrow_mut() = Some((fixture_id, timeline));
    });
    entities
}

/// Evaluate `frames` evenly spaced timestamps on the active benchmark timeline
/// (building `fixture_id` first if not yet cached) and return a deterministic
/// draw-count checksum (`< 0.0` on error).
#[unsafe(no_mangle)]
pub extern "C" fn animatix_wasm_bench_eval(fixture_id: u32, frames: u32) -> f64 {
    let needs_build = ACTIVE_BENCH_TIMELINE
        .with(|slot| slot.borrow().as_ref().map(|(id, _)| *id) != Some(fixture_id));
    if needs_build && animatix_wasm_bench_build(fixture_id) < 0.0 {
        return -1.0;
    }
    let frame_count = frames.max(1);
    let dims = SceneDimensions::default();
    let opts = DebugRenderOptions::default();
    ACTIVE_BENCH_TIMELINE.with(|slot| {
        let borrow = slot.borrow();
        let Some((_, timeline)) = borrow.as_ref() else {
            return -2.0;
        };
        let duration = timeline.duration_seconds().max(1.0);
        let mut checksum = 0.0_f64;
        for step in 0..frame_count {
            let t = (step as f64 / frame_count as f64) * duration;
            let mut no_backend = None;
            let bundle = timeline.evaluate_frame_bundle(t, dims, opts, &mut no_backend);
            checksum += bundle.scene.draws().len() as f64 + (step as f64) * 0.001;
        }
        checksum
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wasm_bench_entrypoints_build_and_evaluate_all_fixtures() {
        for (id, min_entities) in [(0_u32, 14.0), (1, 180.0), (2, 1000.0)] {
            let entities = animatix_wasm_bench_build(id);
            assert!(
                entities >= min_entities,
                "fixture {id}: expected >= {min_entities} entities, got {entities}"
            );
            let c1 = animatix_wasm_bench_eval(id, 8);
            let c2 = animatix_wasm_bench_eval(id, 8);
            assert!(c1 > 0.0, "fixture {id}: checksum should be positive");
            assert_eq!(c1.to_bits(), c2.to_bits(), "fixture {id}: deterministic checksum");
        }
    }
}
