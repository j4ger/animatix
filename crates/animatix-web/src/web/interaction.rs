//! wasm-bindgen dual-clock interaction entry points for `AmxPlayer`.

use wasm_bindgen::prelude::*;

use super::AmxPlayer;

#[wasm_bindgen]
impl AmxPlayer {
    /// Logical scene width in canvas units (used for letterbox pointer mapping).
    pub fn width(&self) -> u32 {
        self.dims.width
    }

    /// Logical scene height in canvas units (used for letterbox pointer mapping).
    pub fn height(&self) -> u32 {
        self.dims.height
    }

    /// Dispatch a pointer event (`click`, `pointer_enter`, `pointer_leave`,
    /// `pointermove`, `pointerdown`, `pointerup`) to the active scene.
    ///
    /// Invalidates frame deduplication when state changes or when the scene
    /// reads `pointer.{x,y,down}`.
    pub fn dispatch_pointer_event(
        &mut self,
        global_time_s: f64,
        event: &str,
        x: f64,
        y: f64,
        down: bool,
    ) -> bool {
        let Some(target) = self.target.as_ref() else {
            return false;
        };
        let changed = target.dispatch_pointer_event_at(global_time_s, event, x, y, down);
        if changed || target.frame_deps_at(global_time_s).reads_pointer() {
            self.dedup.invalidate();
        }
        changed
    }

    /// Advance the independent interaction clock `τ` by `dt_ms`.
    /// Returns `true` if any active pose transition progressed or completed.
    pub fn advance_tau(&mut self, global_time_s: f64, dt_ms: f64) -> bool {
        let Some(target) = self.target.as_ref() else {
            return false;
        };
        let progressed = target.advance_tau_at(global_time_s, dt_ms);
        if progressed {
            self.dedup.invalidate();
        }
        progressed
    }

    /// Compile-time `FrameDeps` bitmask for the active scene at `global_time_s`.
    pub fn frame_deps_bits(&self, global_time_s: f64) -> u8 {
        self.target.as_ref().map(|t| t.frame_deps_at(global_time_s).bits()).unwrap_or(0)
    }

    /// Whether the active scene is completely idle when paused (true 0-`rAF` settling).
    pub fn is_idle_when_paused(&self, global_time_s: f64) -> bool {
        self.target
            .as_ref()
            .is_none_or(|t| t.frame_deps_at(global_time_s).is_idle_when_paused())
    }

    /// Whether the active scene has any in-flight pose transitions on the `τ` clock.
    pub fn has_active_pose_transitions(&self, global_time_s: f64) -> bool {
        self.target
            .as_ref()
            .is_some_and(|t| t.has_active_pose_transitions_at(global_time_s))
    }

    /// Whether the active scene declares any interactive `on` event handlers.
    pub fn has_on_events(&self, global_time_s: f64) -> bool {
        self.target.as_ref().is_some_and(|t| t.has_on_events_at(global_time_s))
    }
}
