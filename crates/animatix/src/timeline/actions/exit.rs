use super::registry::{BuiltinAction, CallableDescriptor};
use crate::diagnostics::Diagnostic;
use crate::easing::Easing;
use crate::timeline::Timeline;
use crate::timeline::actions::BuiltinInvocation;
use crate::timeline::property_track::TrackAccessor;

/// Apply the common fade-out opacity keyframes used by `fade_out` and `remove`.
pub(super) fn apply_fade_out_opacity(
    timeline: &mut Timeline,
    id: crate::timeline::EntityId,
    timing: &super::ActionTiming,
    seed_start: bool,
) {
    let style = std::sync::Arc::make_mut(&mut timeline.world).style_mut(id);
    let start_opacity = style.opacity.get(timing.t_start_ms, 1.0);
    if seed_start {
        style
            .opacity
            .ensure(1.0)
            .add_keyframe(timing.t_start_ms, start_opacity, Easing::Linear);
    } else if timing.delay_ms > 0.0 && timing.t_start_ms > 0 {
        let guard_time = timing.t_start_ms.saturating_sub(1);
        super::ensure_guard_keyframe(&mut style.opacity, guard_time, 1.0);
    }
    style.opacity.ensure(1.0).add_keyframe(timing.t_end_ms, 0.0, timing.easing);
}

/// Fades out the target by animating its overall opacity to 0.
pub struct FadeOut;

impl BuiltinAction for FadeOut {
    fn signature(&self) -> CallableDescriptor {
        animatix_core::builtins::callable::TimelineBuiltin::FadeOut.descriptor().clone()
    }

    fn execute(
        &self,
        action: &BuiltinInvocation,
        time_ms: f64,
        timeline: &mut Timeline,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        super::for_each_action_target(
            action,
            time_ms,
            timeline,
            diagnostics,
            |timeline, target, id, timing, diagnostics| {
                if !super::ensure_target_exists(timeline, target, &action.verb, diagnostics, None) {
                    return;
                }
                apply_fade_out_opacity(timeline, id, timing, timing.duration_ms > 0.0);
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::text_decl_with;
    use super::*;
    use crate::ast::{Expr, Modifier, Stmt, Time};

    #[test]
    fn fade_out_animates_opacity_to_zero() {
        let ast = vec![Stmt::Keyframe {
            cue_group: None,
            time: Time::Seconds(0.0),
            modifiers: vec![],
            body: vec![
                text_decl_with("headline", "Bye"),
                crate::timeline::actions::test_support::invocation_stmt(
                    BuiltinInvocation {
                        verb: "fade_out".to_string(),
                        targets: vec!["headline".to_string()],
                        args: vec![],
                        modifiers: vec![Modifier {
                            name: None,
                            value: Expr::Ident("1s".to_string()),
                        }],
                        byte_span: None,
                        target_index: vec![],
                        target_index_position: vec![],
                    },
                    None,
                ),
            ],
            span: None,
        }];

        let report = Timeline::build_with_diagnostics(&ast, &std::collections::HashMap::new());
        let headline_id = report.output.world.get_id("headline").expect("headline id");
        let style = report.output.world.style(headline_id);

        assert_eq!(style.opacity.get(0, 1.0), 1.0);
        assert!(style.opacity.get(500, 1.0) < 1.0);
        assert!(style.opacity.get(500, 1.0) > 0.0);
        assert_eq!(style.opacity.get(1000, 1.0), 0.0);
        assert!(report.diagnostics.is_empty());
    }

    #[test]
    fn fade_out_targets_backdrop_container_without_ghosting_or_double_fade() {
        let source = concat!(
            "#0s\n",
            "stage: Group {\n",
            "  card: Col, backdrop: true {\n",
            "    title: Text(\"Hello\")\n",
            "  }\n",
            "}\n",
            "#0s\n",
            "fade_out(stage) [1s, linear]\n",
        );
        let (ast, errors) = animatix_syntax::parser::parse_source(source);
        assert!(errors.is_empty(), "parse errors: {errors:?}");
        let timeline = Timeline::build(&ast.expect("ast"));
        let card_id = timeline.world.get_id("card").expect("card");
        let title_id = timeline.world.get_id("title").expect("title");

        let card_mid = timeline.world.style(card_id).opacity.get(500, 1.0);
        let card_end = timeline.world.style(card_id).opacity.get(1000, 1.0);
        let title_mid = timeline.world.style(title_id).opacity.get(500, 1.0);

        assert!(
            (card_mid - 0.5).abs() < 1e-4,
            "expected card opacity 0.5 at 500ms, got {card_mid}"
        );
        assert!(card_end.abs() < 1e-4, "expected card opacity 0.0 at 1000ms, got {card_end}");
        assert!(
            (title_mid - 1.0).abs() < 1e-4,
            "expected child local opacity to remain 1.0 (avoiding double-fade), got {title_mid}"
        );
    }
}
