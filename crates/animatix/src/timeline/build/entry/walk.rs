//! Walk the statements and lower frame-time `always` bodies.

use super::*;

/// Build-walk cursor shared by nested conditional branches, so a keyframe in a
/// branch advances the same build clock a top-level keyframe would.
struct WalkState {
    has_seen_keyframe: bool,
    current_build_time_ms: f64,
}

/// Walk the (speech-lowered) AST, lowering actor declarations, keyframes and
/// actions into the timeline.
///
/// Actors declared before the first keyframe are hidden by default until an
/// entrance reveals them; the saved/restored `default_opacity` is what encodes
/// that. Transcript data is attached during each transcript-capable actor's
/// actual declaration build.
pub(super) fn walk_statements(
    timeline: &mut Timeline,
    ast: &[Stmt],
    diagnostics: &mut Vec<Diagnostic>,
) {
    let mut state = WalkState {
        has_seen_keyframe: false,
        current_build_time_ms: 0.0,
    };
    walk_statements_inner(timeline, ast, &mut state, diagnostics);

    // Names whose frame value can differ from the value captured at plot
    // declaration time — a plot closure reading one of these must resample
    // per frame (see ProceduralPlot::is_dynamic). VariableTrack is
    // piecewise-constant; a nonzero first keyframe or multiple keyframes can
    // change its value as the playhead moves. A single t=0 declaration is a
    // static capture and does not make every plot dynamic.
    refresh_frame_written_vars(timeline);
}

/// Recompute the names whose value can change at evaluation time. Also called
/// after runtime-input validation removes names that collide with static or
/// non-numeric values.
pub(super) fn refresh_frame_written_vars(timeline: &mut Timeline) {
    timeline.frame_written_vars = Timeline::collect_frame_written_vars(&timeline.modifiers);
    timeline.frame_written_vars.extend(
        timeline
            .variable_tracks
            .iter()
            .filter(|(_, track)| {
                track.keyframes.len() > 1 || track.keyframes.keys().any(|time_ms| *time_ms > 0)
            })
            .map(|(name, _)| name.clone()),
    );
    // A configured input can change between evaluations even when it has no
    // authored keyframes. A procedural plot that reads one must be resampled.
    timeline.frame_written_vars.extend(timeline.runtime_input_names.iter().cloned());
}

/// The statement walk proper. `if`/`match` blocks are build-time structural
/// forms: evaluate the condition here, then walk only the branch that is taken
/// so its declarations, keyframes and loop expansions are lowered exactly like
/// top-level statements.
fn walk_statements_inner(
    timeline: &mut Timeline,
    ast: &[Stmt],
    state: &mut WalkState,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for stmt in ast {
        match stmt {
            Stmt::Config { .. } => {},
            Stmt::Keyframe {
                time,
                cue_group,
                body,
                span,
            }
            | Stmt::RelativeKeyframe {
                offset: time,
                cue_group,
                body,
                span,
            } => {
                let base = if matches!(stmt, Stmt::RelativeKeyframe { .. }) {
                    state.current_build_time_ms
                } else {
                    0.0
                };
                let resolved =
                    timeline.resolve_marker_time(time, *span, diagnostics).map(|time| base + time);
                if let (Some(group), Some(time)) = (cue_group, resolved) {
                    for name in &group.names {
                        timeline.named_cues.insert(name.clone(), (time / 1000.0, *span));
                    }
                }
                if stmt.is_cue_only_keyframe() {
                    continue;
                }
                state.has_seen_keyframe = true;
                timeline.default_opacity = 1.0;
                if let Some(time_ms) = resolved {
                    state.current_build_time_ms = time_ms;
                    timeline.record_resolved_marker(*span, time_ms);
                }
                timeline.process_body(state.current_build_time_ms, body, None, diagnostics);
            },
            Stmt::Conditional {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                let eval_env = timeline.build_eval_env(state.current_build_time_ms as u64);
                let branch = match evaluate_expr(condition, &eval_env) {
                    Ok(value) if value.is_truthy() => Some(then_branch.as_slice()),
                    Ok(_) => else_branch.as_deref(),
                    Err(e) => {
                        diagnostics.push(Diagnostic::error(
                            DiagnosticCode::InvalidPropertyValue,
                            DiagnosticPhase::Build,
                            format!("Failed to evaluate `if` condition: {e}; skipping the block."),
                        ));
                        None
                    },
                };
                if let Some(branch) = branch {
                    walk_statements_inner(timeline, branch, state, diagnostics);
                }
            },
            Stmt::Match {
                scrutinee, arms, ..
            } => {
                let eval_env = timeline.build_eval_env(state.current_build_time_ms as u64);
                let value = match evaluate_expr(scrutinee, &eval_env) {
                    Ok(value) => value,
                    Err(e) => {
                        diagnostics.push(Diagnostic::error(
                            DiagnosticCode::ModuleExportEvalError,
                            DiagnosticPhase::Build,
                            format!("Failed to evaluate match scrutinee: {e}; skipping match."),
                        ));
                        continue;
                    },
                };
                let mut matched = false;
                for (pattern, body) in arms {
                    if pattern_matches(pattern, &value) {
                        walk_statements_inner(timeline, body, state, diagnostics);
                        matched = true;
                        break;
                    }
                }
                if !matched
                    && !arms
                        .iter()
                        .any(|(pattern, _)| matches!(pattern, crate::ast::MatchPattern::Wildcard))
                {
                    diagnostics.push(Diagnostic::warning(
                        DiagnosticCode::InvalidPropertyValue,
                        DiagnosticPhase::Build,
                        format!(
                            "match scrutinee evaluated to {value:?} but no arm matched and no `_` wildcard arm was provided"
                        ),
                    ));
                }
            },
            Stmt::ActorDecl { .. }
            | Stmt::Assignment { .. }
            | Stmt::PublicProp { .. }
            | Stmt::Sequence { .. }
            | Stmt::Stagger { .. }
            | Stmt::Expr(..)
            | Stmt::LetDecl { .. }
            | Stmt::Always { .. }
            | Stmt::ForLoop { .. }
            | Stmt::Step { .. } => {
                let saved_opacity = timeline.default_opacity;
                if !state.has_seen_keyframe {
                    timeline.default_opacity = 0.0;
                }
                timeline.process_body(
                    state.current_build_time_ms,
                    std::slice::from_ref(stmt),
                    None,
                    diagnostics,
                );
                timeline.default_opacity = saved_opacity;
            },
            _ => {}, // Config/import/type aliases are handled by earlier phases
        }
    }
}

/// Lower the collected `always` bodies into IR for frame-time interpretation.
///
/// Reuses scene-independent lowered IR when possible, records which targets
/// the programs write, and validates `&label.prop`
/// references against the declared tracks. Runs after the statement walk
/// because it consumes `timeline.modifiers`.
pub(super) fn lower_modifiers(
    timeline: &mut Timeline,
    cached: &[std::sync::Arc<crate::timeline::modifier_runtime::ir::ModifierIrCache>],
    diagnostics: &mut Vec<Diagnostic>,
) {
    // Resolve component public-property aliases once at build time so `always`
    // and `:=` reactive bindings incur zero frame-time lookup overhead.
    if !timeline.modifiers.is_empty() && timeline.world.public_props.present() > 0 {
        let modifiers = std::mem::take(&mut timeline.modifiers);
        let rewritten = {
            let mut resolver = PublicPropModifierResolver {
                timeline,
                diagnostics,
            };
            animatix_syntax::visit::AstFolder::fold_stmts(&mut resolver, modifiers)
        };
        timeline.modifiers = rewritten;
    }

    // Skip lowering when no modifiers exist to avoid empty programs.
    if !timeline.modifiers.is_empty() {
        match crate::timeline::modifier_runtime::ir::ModifierIrCache::lower(
            &timeline.modifiers,
            cached,
        ) {
            Ok(entry) => {
                timeline.modifier_programs.push(std::sync::Arc::clone(&entry.program));
                timeline.modifier_ir_cache = Some(entry);
            },
            Err(e) => {
                diagnostics.push(Diagnostic::warning(
                    DiagnosticCode::ModifierCompilationError,
                    DiagnosticPhase::Build,
                    format!(
                        "Always-block lowering failed: {e}. Modifier execution will be skipped."
                    ),
                ));
            },
        }
    }

    // Collect actor targets written by always blocks / modifiers so the
    // static subtree cache can safely distinguish static actors from dynamic ones.
    timeline.modifier_written_targets.clear();
    for program in &timeline.modifier_programs {
        program.collect_written_targets(&mut timeline.modifier_written_targets);
    }
    let resolved_targets: Vec<_> = timeline
        .modifier_written_targets
        .iter()
        .filter(|label| label.contains('.'))
        .filter_map(|label| {
            let segments: smallvec::SmallVec<[&str; 4]> = label.split('.').collect();
            timeline.world.resolve_path(&segments)
        })
        .collect();
    timeline.modifier_written_targets.extend(resolved_targets);

    // Validate `&label.prop` references at build time: the label must be
    // a declared track and the property must be injectable. The reference
    // resolves at frame time today; this pass moves the common failure
    // (typo'd label or property) to build diagnostics. Runs after IR
    // lowering because it walks the lowered modifier programs.
    let mut prop_refs: Vec<(String, String)> = Vec::new();
    for program in &timeline.modifier_programs {
        program.collect_prop_refs(&mut prop_refs);
    }
    prop_refs.sort();
    prop_refs.dedup();
    for (label, prop) in prop_refs {
        if !timeline.world.tracks.contains_key(&label) {
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::UnknownTargetPath,
                    DiagnosticPhase::Build,
                    format!(
                        "Property reference `&{label}.{prop}` targets an unknown actor '{label}'."
                    ),
                )
                .with_subject(label),
            );
            continue;
        }
        let injectable = crate::timeline::property_registry::resolve_property(prop.as_str())
            .is_some_and(|(schema, _)| {
                schema
                    .flags
                    .contains(crate::timeline::property_registry::PropertyFlags::INJECTABLE)
            });
        if !injectable {
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::UnknownTargetPath,
                    DiagnosticPhase::Build,
                    format!(
                        "Property reference `&{label}.{prop}` names a property that is not injectable."
                    ),
                )
                .with_subject(label),
            );
        }
    }
}

struct PublicPropModifierResolver<'a> {
    timeline: &'a Timeline,
    diagnostics: &'a mut Vec<Diagnostic>,
}

impl animatix_syntax::visit::AstFolder for PublicPropModifierResolver<'_> {
    fn fold_stmt(&mut self, stmt: Stmt) -> Stmt {
        match stmt {
            Stmt::Assignment {
                target,
                property,
                value,
                modifiers,
                easing,
                value_span,
                span,
            } if !target.is_empty()
                && target.iter().all(|seg| matches!(seg, crate::ast::TargetSegment::Static(_))) =>
            {
                if let Some(label) = self.timeline.resolve_hierarchical_target(&target)
                    && let Some(id) = self.timeline.world.get_id(&label)
                {
                    let subject = format!(
                        "{}.{}",
                        crate::timeline::lookup::assignment_target_key(&target),
                        property
                    );
                    if let Some((resolved_id, resolved_label, resolved_prop)) =
                        self.timeline.resolve_public_prop_alias(
                            id,
                            label,
                            &property,
                            span,
                            &subject,
                            self.diagnostics,
                        )
                        && (resolved_id != id || resolved_prop != property)
                    {
                        let resolved_target = resolved_label
                            .split('.')
                            .map(|seg| crate::ast::TargetSegment::Static(seg.to_string()))
                            .collect();
                        return Stmt::Assignment {
                            target: resolved_target,
                            property: resolved_prop,
                            value,
                            modifiers,
                            easing,
                            value_span,
                            span,
                        };
                    }
                }
                Stmt::Assignment {
                    target,
                    property,
                    value,
                    modifiers,
                    easing,
                    value_span,
                    span,
                }
            },
            other => animatix_syntax::visit::walk_fold_stmt(self, other),
        }
    }
}
