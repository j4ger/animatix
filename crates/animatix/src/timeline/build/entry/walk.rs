//! Walk the statements and lower frame-time `always` bodies.

use super::*;

/// Build-walk cursor shared by nested conditional branches, so a keyframe in a
/// branch advances the same build clock a top-level keyframe would.
struct WalkState {
    has_seen_keyframe: bool,
    current_build_time_ms: f64,
    prev_block_max_end_ms: f64,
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
        prev_block_max_end_ms: 0.0,
    };
    walk_statements_inner(timeline, ast, &mut state, diagnostics);

    // Names whose frame value can differ from the value captured at plot
    // declaration time — a plot closure reading one of these must resample
    // per frame (see ProceduralPlot::is_dynamic). A variable track is stepped
    // for `let` declarations and interpolated for timed assignments; a nonzero
    // first keyframe or multiple keyframes can change its value as the playhead
    // moves. A single t=0 declaration is a static capture and does not make
    // every plot dynamic.
    refresh_frame_written_vars(timeline);
}

/// Recompute the names whose value can change at evaluation time. Also called
/// after runtime-input validation removes names that collide with static or
/// non-numeric values.
pub(super) fn refresh_frame_written_vars(timeline: &mut Timeline) {
    let mut written = Timeline::collect_frame_written_vars(&timeline.modifiers);
    written.extend(
        timeline
            .variable_tracks
            .iter()
            .filter(|(_, track)| {
                track.is_time_varying() || track.keyframes.keys().any(|time_ms| *time_ms > 0)
            })
            .map(|(name, _)| name.clone()),
    );
    // A configured input can change between evaluations even when it has no
    // authored keyframes. A procedural plot that reads one must be resampled.
    written.extend(timeline.runtime_input_names.iter().cloned());
    timeline.frame_written_vars = std::sync::Arc::new(written);
}

/// Publish all baked `evolve` `pub state` tracks into `timeline.env.baked_signals`
/// so expressions (`state_var(s)`) can query them in O(1) without touching the bake cache.
pub(super) fn refresh_baked_signals(timeline: &mut Timeline) {
    let mut signals = std::collections::HashMap::new();
    for (name, track) in &timeline.variable_tracks {
        if let Some(baked) = &track.baked {
            signals.insert(name.clone(), baked.clone());
        }
    }
    timeline.env.set_baked_signals(if signals.is_empty() {
        None
    } else {
        Some(std::sync::Arc::new(signals))
    });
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
                modifiers,
                cue_group,
                body,
                span,
                ..
            }
            | Stmt::RelativeKeyframe {
                offset: time,
                modifiers,
                cue_group,
                body,
                span,
                ..
            } => {
                let base = if matches!(stmt, Stmt::RelativeKeyframe { .. }) {
                    state.current_build_time_ms
                } else {
                    0.0
                };
                let resolved =
                    timeline.resolve_marker_time(time, *span, diagnostics).map(|time| base + time);
                run_keyframe_block(
                    timeline,
                    state,
                    resolved,
                    modifiers,
                    cue_group.as_deref(),
                    stmt.is_cue_only_keyframe(),
                    body,
                    *span,
                    diagnostics,
                );
            },
            Stmt::RelativeEndKeyframe {
                offset,
                negative,
                modifiers,
                cue_group,
                body,
                span,
                ..
            } => {
                let offset_ms = match offset {
                    Some(time) => timeline.resolve_marker_time(time, *span, diagnostics),
                    None => Some(0.0),
                };
                let resolved = offset_ms.map(|offset_ms| {
                    let raw = if *negative {
                        state.prev_block_max_end_ms - offset_ms
                    } else {
                        state.prev_block_max_end_ms + offset_ms
                    };
                    if raw < 0.0 {
                        diagnostics.push(
                            Diagnostic::warning(
                                DiagnosticCode::InvalidModifierValue,
                                DiagnosticPhase::Build,
                                format!(
                                    "Relative-end keyframe resolved to {:.3}s before 0s; clamping to 0s.",
                                    raw / 1000.0
                                ),
                            )
                            .with_ast_span(*span),
                        );
                        0.0
                    } else {
                        raw
                    }
                });
                run_keyframe_block(
                    timeline,
                    state,
                    resolved,
                    modifiers,
                    cue_group.as_deref(),
                    stmt.is_cue_only_keyframe(),
                    body,
                    *span,
                    diagnostics,
                );
            },
            Stmt::Conditional {
                condition,
                then_branch,
                else_branch,
                ..
            } => walk_conditional_stmt(
                timeline,
                condition,
                then_branch,
                else_branch.as_deref(),
                state,
                diagnostics,
            ),
            Stmt::Match {
                scrutinee, arms, ..
            } => walk_match_stmt(timeline, scrutinee, arms, state, diagnostics),
            Stmt::ActorDecl { .. }
            | Stmt::Assignment { .. }
            | Stmt::ReactiveBinding { .. }
            | Stmt::PublicProp { .. }
            | Stmt::Sequence { .. }
            | Stmt::Stagger { .. }
            | Stmt::Expr { .. }
            | Stmt::LetDecl { .. }
            | Stmt::Always { .. }
            | Stmt::ForLoop { .. }
            | Stmt::Step { .. }
            | Stmt::Block { .. }
            | Stmt::Evolve { .. } => {
                let saved_opacity = timeline.default_opacity;
                let prev_block_end = timeline.current_block_max_end_ms;
                timeline.current_block_max_end_ms = state.current_build_time_ms;
                if !state.has_seen_keyframe {
                    timeline.default_opacity = 0.0;
                }
                timeline.process_body(
                    state.current_build_time_ms,
                    std::slice::from_ref(stmt),
                    None,
                    diagnostics,
                );
                if !state.has_seen_keyframe {
                    state.prev_block_max_end_ms =
                        state.prev_block_max_end_ms.max(timeline.current_block_max_end_ms);
                }
                timeline.current_block_max_end_ms = prev_block_end;
                timeline.default_opacity = saved_opacity;
            },
            _ => {}, // Config/import/type aliases are handled by earlier phases
        }
    }
}

fn walk_conditional_stmt(
    timeline: &mut Timeline,
    condition: &crate::ast::Expr,
    then_branch: &[Stmt],
    else_branch: Option<&[Stmt]>,
    state: &mut WalkState,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let eval_env = timeline.build_eval_env(state.current_build_time_ms as u64);
    let branch = match evaluate_expr(condition, &eval_env) {
        Ok(value) if value.is_truthy() => Some(then_branch),
        Ok(_) => else_branch,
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
}

fn walk_match_stmt(
    timeline: &mut Timeline,
    scrutinee: &crate::ast::Expr,
    arms: &[(crate::ast::MatchPattern, Vec<Stmt>)],
    state: &mut WalkState,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let eval_env = timeline.build_eval_env(state.current_build_time_ms as u64);
    let value = match evaluate_expr(scrutinee, &eval_env) {
        Ok(value) => value,
        Err(e) => {
            diagnostics.push(Diagnostic::error(
                DiagnosticCode::ModuleExportEvalError,
                DiagnosticPhase::Build,
                format!("Failed to evaluate match scrutinee: {e}; skipping match."),
            ));
            return;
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
}

fn run_keyframe_block(
    timeline: &mut Timeline,
    state: &mut WalkState,
    resolved: Option<f64>,
    modifiers: &[Modifier],
    cue_group: Option<&crate::ast::CueGroup>,
    is_cue_only: bool,
    body: &[Stmt],
    span: Option<crate::ast::Span>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if let (Some(group), Some(time)) = (cue_group, resolved) {
        for name in &group.names {
            timeline.named_cues.insert(name.clone(), (time / 1000.0, span));
        }
    }
    if is_cue_only {
        return;
    }
    state.has_seen_keyframe = true;
    timeline.default_opacity = 1.0;
    if let Some(time_ms) = resolved {
        state.current_build_time_ms = time_ms;
        timeline.record_resolved_marker(span, time_ms);
        timeline.max_authored_marker_ms =
            timeline.max_authored_marker_ms.max(time_ms.round().max(0.0) as u64);
    }
    let block_timing = if modifiers.is_empty() {
        None
    } else {
        let parsed = parse_block_timing_modifiers(modifiers, diagnostics);
        (!parsed.is_empty()).then_some(parsed)
    };
    let prev_block_end = timeline.current_block_max_end_ms;
    let prev_block_timing = timeline.active_block_timing;
    timeline.current_block_max_end_ms = state.current_build_time_ms;
    timeline.active_block_timing = block_timing;
    timeline.process_body(state.current_build_time_ms, body, None, diagnostics);
    state.prev_block_max_end_ms = timeline.current_block_max_end_ms;
    timeline.current_block_max_end_ms = prev_block_end;
    timeline.active_block_timing = prev_block_timing;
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
                if matches!(
                    e,
                    crate::timeline::modifier_runtime::ir::IrLowerError::CompoundAssignment
                ) {
                    diagnostics.push(Diagnostic::error(
                        DiagnosticCode::InvalidCompoundAssignment,
                        DiagnosticPhase::Build,
                        e.to_string(),
                    ));
                } else if matches!(
                    e,
                    crate::timeline::modifier_runtime::ir::IrLowerError::BroadcastTarget
                ) {
                    diagnostics.push(Diagnostic::error(
                        DiagnosticCode::InvalidAssignmentTarget,
                        DiagnosticPhase::Build,
                        e.to_string(),
                    ));
                } else {
                    diagnostics.push(Diagnostic::warning(
                        DiagnosticCode::ModifierCompilationError,
                        DiagnosticPhase::Build,
                        format!(
                            "Always-block lowering failed: {e}. Modifier execution will be skipped."
                        ),
                    ));
                }
            },
        }
    }

    // Collect actor targets written by always blocks / modifiers so the
    // static subtree cache can safely distinguish static actors from dynamic ones.
    let mut written_targets = std::collections::HashSet::new();
    for program in &timeline.modifier_programs {
        program.collect_written_targets(&mut written_targets);
    }
    let resolved_targets: Vec<_> = written_targets
        .iter()
        .filter(|label| label.contains('.'))
        .filter_map(|label| {
            let segments: smallvec::SmallVec<[&str; 4]> = label.split('.').collect();
            timeline.world.resolve_path(&segments).or_else(|| {
                if segments.len() >= 2 && segments.last() == Some(&"view") {
                    let prefix = &segments[..segments.len() - 1];
                    let direct = (prefix.len() == 1 && timeline.world.get_id(prefix[0]).is_some())
                        .then(|| prefix[0].to_string());
                    direct.or_else(|| timeline.world.resolve_path(prefix))
                } else {
                    None
                }
            })
        })
        .collect();
    written_targets.extend(resolved_targets);
    timeline.modifier_written_targets = std::sync::Arc::new(written_targets);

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
