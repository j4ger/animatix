use super::registry::{BuiltinAction, CallableDescriptor};
use crate::diagnostics::Diagnostic;
use crate::easing::Easing;
use crate::timeline::Timeline;
use crate::timeline::actions::BuiltinInvocation;
use crate::timeline::property_track::TrackAccessor;

/// Parse a blend mode string into a `peniko::Mix` variant.
pub(crate) fn parse_blend_mode(s: &str) -> Option<peniko::Mix> {
    match s {
        "difference" => Some(peniko::Mix::Difference),
        "exclusion" => Some(peniko::Mix::Exclusion),
        "normal" => Some(peniko::Mix::Normal),
        "multiply" => Some(peniko::Mix::Multiply),
        "screen" => Some(peniko::Mix::Screen),
        "overlay" => Some(peniko::Mix::Overlay),
        _ => None,
    }
}

fn term_selector(
    action: &BuiltinInvocation,
    timeline: &Timeline,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<Option<String>, ()> {
    let Some(modifier) = action.modifiers.iter().find(|m| m.name.as_deref() == Some("term")) else {
        return Ok(None);
    };
    if let Ok(crate::timeline::Value::Str(term)) =
        crate::timeline::evaluate_expr(&modifier.value, &timeline.env)
        && !term.trim().is_empty()
    {
        Ok(Some(term.to_string()))
    } else {
        diagnostics.push(Diagnostic::error(
            crate::diagnostics::DiagnosticCode::InvalidModifierValue,
            crate::diagnostics::DiagnosticPhase::Build,
            "highlight term must be a nonempty string",
        ));
        Err(())
    }
}

fn valid_term_target(
    timeline: &Timeline,
    id: crate::timeline::EntityId,
    diagnostics: &mut Vec<Diagnostic>,
) -> bool {
    if timeline.world.caps(id).text == Some(crate::timeline::TextKind::Math) {
        return true;
    }
    diagnostics.push(Diagnostic::error(
        crate::diagnostics::DiagnosticCode::InvalidModifierValue,
        crate::diagnostics::DiagnosticPhase::Build,
        "term selects a named term on a Math actor",
    ));
    false
}

fn parse_highlight_opacity(
    action: &BuiltinInvocation,
    timeline: &Timeline,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<f32, ()> {
    let Some(m) = action.modifiers.iter().find(|m| m.name.as_deref() == Some("opacity")) else {
        return Ok(1.0);
    };
    match crate::timeline::evaluate_expr(&m.value, &timeline.env) {
        Ok(crate::timeline::Value::Num(n)) if n.is_finite() && (0.0..=1.0).contains(&n) => {
            Ok(n as f32)
        },
        _ => {
            diagnostics.push(Diagnostic::error(
                crate::diagnostics::DiagnosticCode::InvalidModifierValue,
                crate::diagnostics::DiagnosticPhase::Build,
                "highlight opacity must be a number between 0 and 1",
            ));
            Err(())
        },
    }
}

/// Highlight action fades in a colored overlay behind equation fragments.
pub struct Highlight;

impl BuiltinAction for Highlight {
    fn signature(&self) -> CallableDescriptor {
        animatix_core::builtins::callable::TimelineBuiltin::Highlight
            .descriptor()
            .clone()
    }

    fn execute(
        &self,
        action: &BuiltinInvocation,
        time_ms: f64,
        timeline: &mut Timeline,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let timing = super::ActionTiming::parse(action, time_ms, diagnostics);
        let easing = timing.easing;
        let Ok(term) = term_selector(action, timeline, diagnostics) else {
            return;
        };

        let t_start_ms = timing.t_start_ms;
        let t_end_ms = timing.t_end_ms;

        // Parse optional color modifier (default: white [1,1,1,1])
        let color = if let Some(modifier) =
            action.modifiers.iter().find(|m| m.name.as_deref() == Some("color"))
        {
            match crate::timeline::utils::resolve_color_in_env(&modifier.value, &timeline.env) {
                Ok(Some(color)) => Some(color),
                result => {
                    tracing::warn!(?result, "highlight color could not be resolved");
                    diagnostics.push(crate::diagnostics::Diagnostic::error(
                        crate::diagnostics::DiagnosticCode::InvalidModifierValue,
                        crate::diagnostics::DiagnosticPhase::Build,
                        "highlight color must be a Color value",
                    ));
                    return;
                },
            }
        } else {
            None
        };

        // Parse optional blend modifier (default: "normal")
        let (blend_name, blend) = if let Some(modifier) =
            action.modifiers.iter().find(|m| m.name.as_deref() == Some("blend"))
        {
            let bare_keyword = match &modifier.value {
                crate::ast::Expr::Ident(ident) => {
                    parse_blend_mode(ident).map(|mix| (ident.clone(), mix))
                },
                _ => None,
            };
            let parsed = bare_keyword.or_else(|| {
                match crate::timeline::evaluate_expr(&modifier.value, &timeline.env) {
                    Ok(crate::timeline::Value::Str(s)) => {
                        parse_blend_mode(&s).map(|mix| (s.to_string(), mix))
                    },
                    _ => None,
                }
            });
            let Some(pair) = parsed else {
                diagnostics.push(crate::diagnostics::Diagnostic::error(
                    crate::diagnostics::DiagnosticCode::InvalidModifierValue,
                    crate::diagnostics::DiagnosticPhase::Build,
                    "highlight blend must be one of: normal, difference, exclusion, multiply, screen, overlay",
                ));
                return;
            };
            pair
        } else {
            ("normal".to_string(), peniko::Mix::Normal)
        };

        // Parse optional padding modifier
        let padding = action
            .modifiers
            .iter()
            .find(|m| m.name.as_deref() == Some("padding"))
            .and_then(|m| {
                crate::timeline::evaluate_expr(&m.value, &timeline.env)
                    .ok()
                    .map(|v| v.as_num() as f32)
            });

        // Parse optional radius modifier
        let radius = action
            .modifiers
            .iter()
            .find(|m| m.name.as_deref() == Some("radius"))
            .and_then(|m| {
                crate::timeline::evaluate_expr(&m.value, &timeline.env)
                    .ok()
                    .map(|v| v.as_num() as f32)
            });

        let outline = if let Some(m) =
            action.modifiers.iter().find(|m| m.name.as_deref() == Some("outline"))
        {
            match crate::timeline::evaluate_expr(&m.value, &timeline.env) {
                Ok(crate::timeline::Value::Num(n)) if n.is_finite() && n >= 0.0 => n as f32,
                _ => {
                    diagnostics.push(Diagnostic::error(
                        crate::diagnostics::DiagnosticCode::InvalidModifierValue,
                        crate::diagnostics::DiagnosticPhase::Build,
                        "highlight outline must be a nonnegative width",
                    ));
                    return;
                },
            }
        } else {
            0.0
        };

        let Ok(target_opacity) = parse_highlight_opacity(action, timeline, diagnostics) else {
            return;
        };

        for target in &action.targets {
            if !super::ensure_target_exists(timeline, target, &action.verb, diagnostics, None) {
                continue;
            }

            let Some(id) = timeline.world.get_id(target) else {
                continue;
            };

            if let Some(name) = &term {
                if !valid_term_target(timeline, id, diagnostics) {
                    continue;
                }
                let highlight =
                    timeline.world.ensure_highlight(id).terms.entry(name.clone()).or_default();
                highlight.styles.insert(
                    t_start_ms,
                    crate::timeline::animation_track::TermHighlightStyle {
                        color: color.unwrap_or([1.0; 4]),
                        blend: blend_name.to_string(),
                        padding: padding.unwrap_or(4.0),
                        radius: radius.unwrap_or(2.0),
                        outline,
                    },
                );
                highlight.fade_to(t_start_ms, t_end_ms, target_opacity, easing);
                continue;
            }

            // Set highlight color keyframe if specified
            let hl = timeline.world.ensure_highlight(id);
            hl.outlines.insert(t_start_ms, outline);
            if let Some(c) = color {
                hl.highlight_color.ensure([1.0, 1.0, 1.0, 1.0]).add_keyframe(
                    t_start_ms,
                    c,
                    Easing::Linear,
                );
            }

            // Set highlight padding keyframe if specified
            if let Some(p) = padding {
                hl.highlight_padding.ensure(4.0).add_keyframe(t_start_ms, p, Easing::Linear);
            }

            // Set highlight radius keyframe if specified
            if let Some(r) = radius {
                hl.highlight_radius.ensure(2.0).add_keyframe(t_start_ms, r, Easing::Linear);
            }

            // Set blend mode (non-animated configuration value)
            hl.highlight_blend = blend;

            // Animate highlight opacity: current → target_opacity
            let start_opacity = hl.highlight_opacity.get(t_start_ms, 0.0);
            hl.highlight_opacity.ensure(0.0).add_keyframe(
                t_start_ms,
                start_opacity,
                Easing::Linear,
            );
            hl.highlight_opacity.ensure(0.0).add_keyframe(t_end_ms, target_opacity, easing);
        }
    }
}

/// Unhighlight action fades out the highlight overlay on equation fragments.
pub struct Unhighlight;

impl BuiltinAction for Unhighlight {
    fn signature(&self) -> CallableDescriptor {
        animatix_core::builtins::callable::TimelineBuiltin::Unhighlight
            .descriptor()
            .clone()
    }

    fn execute(
        &self,
        action: &BuiltinInvocation,
        time_ms: f64,
        timeline: &mut Timeline,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let timing = super::ActionTiming::parse(action, time_ms, diagnostics);
        let easing = timing.easing;
        let Ok(term) = term_selector(action, timeline, diagnostics) else {
            return;
        };

        let t_start_ms = timing.t_start_ms;
        let t_end_ms = timing.t_end_ms;

        for target in &action.targets {
            if !super::ensure_target_exists(timeline, target, &action.verb, diagnostics, None) {
                continue;
            }

            let Some(id) = timeline.world.get_id(target) else {
                continue;
            };

            if let Some(name) = &term {
                if !valid_term_target(timeline, id, diagnostics) {
                    continue;
                }
                let highlight =
                    timeline.world.ensure_highlight(id).terms.entry(name.clone()).or_default();
                highlight.fade_to(t_start_ms, t_end_ms, 0.0, easing);
                continue;
            }
            // Animate highlight opacity: current → 0
            let hl = timeline.world.ensure_highlight(id);
            let start_opacity = hl.highlight_opacity.get(t_start_ms, 1.0);
            hl.highlight_opacity.ensure(0.0).add_keyframe(
                t_start_ms,
                start_opacity,
                Easing::Linear,
            );
            hl.highlight_opacity.ensure(0.0).add_keyframe(t_end_ms, 0.0, easing);
        }
    }
}

#[cfg(test)]
#[path = "highlight_tests.rs"]
mod tests;
