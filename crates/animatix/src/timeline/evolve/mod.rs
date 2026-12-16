//! Stateful time-evolving simulation (`evolve`) runtime data structures,
//! lowering pass, and fast-slot integration VM.

mod bytecode;
pub(crate) mod cache;
pub(crate) mod exec;
pub(crate) mod lower;
mod lower_expr;
pub(crate) mod series;
#[cfg(test)]
mod tests;

use std::fmt;

use crate::ast::{Modifier, Span, Stmt};
use crate::timeline::env::Environment;
use crate::timeline::types::BuildQuality;

pub use cache::{DEFAULT_EVOLVE_CACHE_MAX_BYTES, EvolveBakeCache};
#[cfg(test)]
pub(crate) use exec::EvolveBakeOutcome;
pub(crate) use exec::bake_evolve_blocks;
#[cfg(test)]
pub use series::BakedData;
pub use series::{BakedSeries, BakedTrackState};

/// Deferred `evolve` simulation block captured during the AST walk and baked
/// after scene traversal completes.
#[derive(Clone)]
pub(crate) struct PendingEvolveBlock {
    /// Modifiers attached to the `evolve [...]` header (`dt`, `from`, `to`, `duration`, `sample_rate`).
    pub modifiers: Vec<Modifier>,
    /// Body statements (leading `StateDecl`s followed by per-step updates).
    pub body: Vec<Stmt>,
    /// Source span of the `evolve` block.
    pub span: Option<Span>,
    /// Enclosing timeline timestamp in milliseconds when the block was encountered.
    pub at_ms: u64,
    /// Snapshot of the lexical environment at the point of declaration.
    pub initial_env: Environment,
    /// Names of `pub state` variables registered as `Pending` during walk, in declaration order.
    pub pub_state_names: Vec<String>,
}

impl fmt::Debug for PendingEvolveBlock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PendingEvolveBlock")
            .field("modifiers", &self.modifiers)
            .field("body_len", &self.body.len())
            .field("span", &self.span)
            .field("at_ms", &self.at_ms)
            .field("pub_state_names", &self.pub_state_names)
            .finish()
    }
}

/// Resource budgets and default integrator parameters for `evolve` baking.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EvolveBakeConfig {
    /// Maximum integration steps permitted for a single `evolve` block.
    pub per_block_step_cap: usize,
    /// Maximum cumulative integration steps across all `evolve` blocks in a scene.
    pub scene_step_cap: usize,
    /// Maximum cumulative backing buffer memory (in bytes) for baked series in a scene.
    pub scene_memory_cap_bytes: usize,
    /// Default fixed integration timestep in seconds (`1/120`).
    pub default_dt_s: f64,
    /// Default output sample rate in Hz (`60.0`).
    pub default_sample_rate_hz: f64,
}

impl Default for EvolveBakeConfig {
    fn default() -> Self {
        #[cfg(target_arch = "wasm32")]
        const DEFAULT_SCENE_STEPS: usize = 100_000;
        #[cfg(not(target_arch = "wasm32"))]
        const DEFAULT_SCENE_STEPS: usize = 500_000;

        #[cfg(target_arch = "wasm32")]
        const DEFAULT_MEMORY_CAP: usize = 8 * 1024 * 1024;
        #[cfg(not(target_arch = "wasm32"))]
        const DEFAULT_MEMORY_CAP: usize = 32 * 1024 * 1024;

        Self {
            per_block_step_cap: 200_000,
            scene_step_cap: DEFAULT_SCENE_STEPS,
            scene_memory_cap_bytes: DEFAULT_MEMORY_CAP,
            default_dt_s: 1.0 / 120.0,
            default_sample_rate_hz: 60.0,
        }
    }
}

impl EvolveBakeConfig {
    /// Build an `EvolveBakeConfig` tuned for the given [`BuildQuality`].
    pub fn for_quality(quality: BuildQuality) -> Self {
        let mut cfg = Self::default();
        if matches!(quality, BuildQuality::Draft) {
            cfg.scene_step_cap = cfg.scene_step_cap.min(100_000);
        }
        cfg
    }
}
