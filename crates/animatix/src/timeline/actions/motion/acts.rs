use super::helpers::*;
use super::*;

/// Translate the target by a relative offset.
pub struct Shift;

impl BuiltinAction for Shift {
    fn signature(&self) -> CallableDescriptor {
        animatix_core::builtins::callable::TimelineBuiltin::Shift.descriptor().clone()
    }

    fn execute(
        &self,
        action: &BuiltinInvocation,
        time_ms: f64,
        timeline: &mut Timeline,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let Some(shift_by) = parse_vec2_modifier(
            &action.modifiers,
            timeline,
            "by",
            "Shift action requires a 'by' vec2 modifier such as [by: (40, -24)].",
            diagnostics,
        ) else {
            return;
        };

        let timing =
            super::super::ActionTiming::parse_excluding(action, &["by"], time_ms, diagnostics);

        apply_motion_offset(action, timing, MotionOffset::By(shift_by), timeline, diagnostics);
    }
}

/// Applies a relative local rotation (in radians) to the target.
pub struct Rotate;

impl BuiltinAction for Rotate {
    fn signature(&self) -> CallableDescriptor {
        animatix_core::builtins::callable::TimelineBuiltin::Rotate.descriptor().clone()
    }

    fn execute(
        &self,
        action: &BuiltinInvocation,
        time_ms: f64,
        timeline: &mut Timeline,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let Some(angle_by) = parse_num_modifier(
            &action.modifiers,
            timeline,
            "by",
            "Rotate action requires a numeric 'by' modifier (e.g. [by: 1.5708] for radians, or [by: deg(90)])",
            diagnostics,
        ) else {
            return;
        };

        let timing =
            super::super::ActionTiming::parse_excluding(action, &["by"], time_ms, diagnostics);
        apply_scalar_motion(
            action,
            timing,
            ScalarMotion::RotateBy(angle_by),
            timeline,
            diagnostics,
        );
    }
}

/// Applies a relative uniform local scale factor to the target.
pub struct Scale;

impl BuiltinAction for Scale {
    fn signature(&self) -> CallableDescriptor {
        animatix_core::builtins::callable::TimelineBuiltin::Scale.descriptor().clone()
    }

    fn execute(
        &self,
        action: &BuiltinInvocation,
        time_ms: f64,
        timeline: &mut Timeline,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let Some(scale_by) = parse_positive_num_modifier(
            &action.modifiers,
            timeline,
            "by",
            "Scale action requires a positive numeric 'by' modifier such as [by: 1.5].",
            diagnostics,
        ) else {
            return;
        };

        let timing =
            super::super::ActionTiming::parse_excluding(action, &["by"], time_ms, diagnostics);
        apply_scalar_motion(action, timing, ScalarMotion::ScaleBy(scale_by), timeline, diagnostics);
    }
}
