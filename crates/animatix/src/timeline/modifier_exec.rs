//! Modifier statement execution (Dual-Rail VM with IR interpreter fallback).
//!
//! Modifier bodies (`always`, `drive`, reactive bindings) are compiled to 8-byte
//! Dual-Rail VM programs (`timeline::compiler` + `timeline::vm`) at build/finalize
//! time and executed via [`crate::timeline::modifiers::execute_compiled_modifier`].
//! Blocks containing unsupported dynamic constructs fall back transparently to
//! [`modifier_runtime::ir::execute_with_geometry`].

use super::modifier_runtime::ir::{ModifierGeometry, ModifierIrProgram, execute_with_geometry};
use super::modifiers::FrameOverrides;
use super::modifiers::execute_compiled_modifier;
use super::{EvalError, SceneDimensions, Timeline, Value};

impl Timeline {
    /// Execute a lowered modifier IR program against the current frame environment.
    pub fn apply_modifier_program(
        &self,
        program: &ModifierIrProgram,
        time_ms: u64,
        scene_dimensions: SceneDimensions,
        frame_env: &mut super::Environment,
        overrides: &mut std::collections::HashMap<String, std::collections::HashMap<String, Value>>,
    ) -> Result<(), EvalError> {
        let mut typed = FrameOverrides::from_legacy_map(&self.world, overrides);
        let result = self.apply_modifier_program_into(
            program,
            time_ms,
            scene_dimensions,
            frame_env,
            &mut typed,
        );
        typed.copy_into_legacy_map(&self.world, overrides);
        result
    }

    /// Execute a lowered modifier IR program directly into a pooled [`FrameOverrides`] buffer.
    pub(crate) fn apply_modifier_program_into(
        &self,
        program: &ModifierIrProgram,
        time_ms: u64,
        scene_dimensions: SceneDimensions,
        frame_env: &mut super::Environment,
        overrides: &mut FrameOverrides,
    ) -> Result<(), EvalError> {
        let _stage = crate::perf::ScopedStage::new(crate::perf::stage::MODIFIER_EXEC);
        let geometry = ModifierGeometry {
            timeline: self,
            time_ms,
            dimensions: scene_dimensions,
        };
        if !self.compiled_modifiers.is_empty()
            && let Some(idx) =
                self.modifier_programs.iter().position(|p| std::ptr::eq(p.as_ref(), program))
            && let Some(compiled) = self.compiled_modifiers.get(idx)
            && execute_compiled_modifier(
                compiled,
                time_ms,
                self.playback_duration_seconds(),
                scene_dimensions,
                frame_env,
                overrides,
                Some(geometry),
            )
        {
            return Ok(());
        }
        execute_with_geometry(program, frame_env, overrides, Some(geometry))
    }
}
