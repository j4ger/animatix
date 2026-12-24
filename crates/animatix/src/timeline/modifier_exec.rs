//! Modifier statement execution (Dual-Rail VM with direct-AST fallback).
//!
//! Modifier bodies (`always`, `drive`, reactive bindings) are compiled to 8-byte
//! Dual-Rail VM programs (`timeline::compiler` + `timeline::vm`) at build/finalize
//! time and executed via `crate::timeline::modifiers::execute_compiled_modifier`.
//! Blocks containing unsupported dynamic constructs fall back transparently to
//! `crate::timeline::modifiers::execute_stmts_with_geometry`.

use super::modifiers::{
    CompiledModifierPlan, CompiledModifierSegment, FrameOverrides, ModifierBlock, ModifierGeometry,
    execute_compiled_modifier, execute_stmts_with_geometry,
};
use super::{EvalError, SceneDimensions, Timeline};

impl Timeline {
    /// Execute a modifier block against the current frame environment, writing
    /// property overrides into `overrides`.
    pub fn apply_modifier_program(
        &self,
        program: &ModifierBlock,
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
            && let Some(plan) = self.compiled_modifiers.get(idx)
        {
            let duration_s = self.playback_duration_seconds();
            match plan {
                CompiledModifierPlan::Full(compiled) => {
                    if execute_compiled_modifier(
                        compiled,
                        time_ms,
                        duration_s,
                        scene_dimensions,
                        frame_env,
                        overrides,
                        Some(geometry),
                    ) {
                        return Ok(());
                    }
                },
                CompiledModifierPlan::Mixed(segments) => {
                    for seg in segments {
                        match seg {
                            CompiledModifierSegment::Vm { program, fallback } => {
                                if !execute_compiled_modifier(
                                    program,
                                    time_ms,
                                    duration_s,
                                    scene_dimensions,
                                    frame_env,
                                    overrides,
                                    Some(geometry),
                                ) {
                                    execute_stmts_with_geometry(
                                        fallback,
                                        frame_env,
                                        overrides,
                                        Some(geometry),
                                    )?;
                                }
                            },
                            CompiledModifierSegment::Ast(stmts) => {
                                execute_stmts_with_geometry(
                                    stmts,
                                    frame_env,
                                    overrides,
                                    Some(geometry),
                                )?;
                            },
                        }
                    }
                    return Ok(());
                },
            }
        }
        execute_stmts_with_geometry(&program.statements, frame_env, overrides, Some(geometry))
    }
}
