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
    for (name, track) in timeline.variable_tracks.iter() {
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
            | Stmt::Evolve { .. }
            | Stmt::PoseDecl { .. }
            | Stmt::OnEvent { .. } => {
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
    let prev_birth_index = timeline.active_block_birth_index;
    timeline.current_block_max_end_ms = state.current_build_time_ms;
    timeline.active_block_timing = block_timing;
    timeline.active_block_birth_index = 0;
    timeline.process_body(state.current_build_time_ms, body, None, diagnostics);
    state.prev_block_max_end_ms = timeline.current_block_max_end_ms;
    timeline.current_block_max_end_ms = prev_block_end;
    timeline.active_block_timing = prev_block_timing;
    timeline.active_block_birth_index = prev_birth_index;
}

/// Lower the collected `always` bodies into IR for frame-time interpretation.
///
/// Reuses scene-independent lowered IR when possible, records which targets
/// the programs write, and validates `&label.prop`
/// references against the declared tracks. Runs after the statement walk
/// because it consumes `timeline.modifiers`.
pub(super) fn lower_modifiers(
    timeline: &mut Timeline,
    cached: &[std::sync::Arc<crate::timeline::modifiers::ModifierCache>],
    diagnostics: &mut Vec<Diagnostic>,
) {
    // Skip validation when no modifiers exist to avoid empty blocks.
    if !timeline.modifiers.is_empty() {
        match crate::timeline::modifiers::ModifierCache::build(&timeline.modifiers, cached) {
            Ok(entry) => {
                timeline.modifier_programs.push(std::sync::Arc::clone(&entry.block));
                timeline.modifier_cache = Some(entry);
            },
            Err(e) => {
                if matches!(
                    e,
                    crate::timeline::modifiers::ModifierValidateError::CompoundAssignment
                ) {
                    diagnostics.push(Diagnostic::error(
                        DiagnosticCode::InvalidCompoundAssignment,
                        DiagnosticPhase::Build,
                        e.to_string(),
                    ));
                } else if matches!(
                    e,
                    crate::timeline::modifiers::ModifierValidateError::BroadcastTarget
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

    let mut layout_targets = std::collections::HashSet::new();
    for program in &timeline.modifier_programs {
        program.collect_layout_written_targets(&mut layout_targets);
    }
    let resolved_layout_targets: Vec<_> = layout_targets
        .iter()
        .filter(|label| label.contains('.'))
        .filter_map(|label| {
            let segments: smallvec::SmallVec<[&str; 4]> = label.split('.').collect();
            timeline.world.resolve_path(&segments)
        })
        .collect();
    layout_targets.extend(resolved_layout_targets);
    timeline.modifier_layout_targets = std::sync::Arc::new(layout_targets);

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

    validate_always_targets(timeline, diagnostics);
}

/// Warn about assignment targets inside `always` blocks that do not resolve to
/// any declared actor, variable track, object binding, or reserved built-in
/// target (`scene.*`, `camera.*`).
///
/// Mirrors the `#Ns` keyframe target check at warning severity so mis-prefixed
/// targets (for example `frame.split.blade_a` after slot expansion promoted
/// `blade_a` to top level) surface in `animatix check` instead of silently
/// doing nothing at frame time.
fn validate_always_targets(timeline: &Timeline, diagnostics: &mut Vec<Diagnostic>) {
    let mut locals = std::collections::HashSet::new();
    let mut undo = Vec::new();
    let mut reported = std::collections::HashSet::new();
    walk_always_target_checks(
        timeline,
        &timeline.modifiers,
        &mut locals,
        &mut undo,
        &mut reported,
        diagnostics,
    );
}

fn push_scoped_local(
    locals: &mut std::collections::HashSet<String>,
    undo: &mut Vec<String>,
    name: &str,
) {
    if locals.insert(name.to_owned()) {
        undo.push(name.to_owned());
    }
}

fn restore_scoped_locals(
    locals: &mut std::collections::HashSet<String>,
    undo: &mut Vec<String>,
    mark: usize,
) {
    for name in undo.drain(mark..) {
        locals.remove(&name);
    }
}

fn walk_always_target_checks(
    timeline: &Timeline,
    stmts: &[Stmt],
    locals: &mut std::collections::HashSet<String>,
    undo: &mut Vec<String>,
    reported: &mut std::collections::HashSet<String>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for stmt in stmts {
        match stmt {
            Stmt::LetDecl { name, .. } => {
                push_scoped_local(locals, undo, name);
            },
            Stmt::Assignment {
                target,
                property,
                span,
                ..
            } => {
                let Some(crate::timeline::modifiers::block::TargetKind::Static(parts)) =
                    crate::timeline::modifiers::block::classify_target(target)
                else {
                    // Indexed / dynamic array targets (e.g. `bars[i].color`)
                    // resolve per frame and are skipped to avoid false positives.
                    continue;
                };
                if parts.is_empty() {
                    continue;
                }
                let root = parts[0];
                // Skip reserved built-in targets, lexical bindings, object
                // bindings, and single-segment variable tracks.
                if root == "scene"
                    || root == "camera"
                    || locals.contains(root)
                    || matches!(timeline.env.get(root), Some(Value::Object(..)))
                    || matches!(timeline.env_base.get(root), Some(Value::Object(..)))
                    || (parts.len() == 1 && timeline.variable_tracks.contains_key(root))
                {
                    continue;
                }
                let resolves = timeline.world.resolve_path(&parts).is_some()
                    || (parts.len() >= 2
                        && parts.last() == Some(&"view")
                        && timeline.world.resolve_path(&parts[..parts.len() - 1]).is_some());
                if resolves {
                    continue;
                }
                let target_key = parts.join(".");
                if !reported.insert(target_key.clone()) {
                    continue;
                }
                let (suggestion, is_suffix) =
                    best_always_target_suggestion(&target_key, &timeline.world);
                let hint = suggestion
                    .map(|candidate| {
                        if is_suffix {
                            format!(
                                " Did you mean '{candidate}'? Component and Space3D descendant actors are addressed by their flat label."
                            )
                        } else {
                            format!(" Did you mean '{candidate}'?")
                        }
                    })
                    .unwrap_or_default();
                diagnostics.push(
                    Diagnostic::warning(
                        DiagnosticCode::UnknownTargetPath,
                        DiagnosticPhase::Build,
                        format!(
                            "Always block target '{target_key}' does not resolve to a declared actor or nested label; this assignment will have no effect.{hint}"
                        ),
                    )
                    .with_subject(format!("{target_key}.{property}"))
                    .with_ast_span(*span),
                );
            },
            Stmt::Conditional {
                then_branch,
                else_branch,
                ..
            } => {
                let mark = undo.len();
                walk_always_target_checks(
                    timeline,
                    then_branch,
                    locals,
                    undo,
                    reported,
                    diagnostics,
                );
                restore_scoped_locals(locals, undo, mark);
                if let Some(else_stmts) = else_branch {
                    let mark = undo.len();
                    walk_always_target_checks(
                        timeline,
                        else_stmts,
                        locals,
                        undo,
                        reported,
                        diagnostics,
                    );
                    restore_scoped_locals(locals, undo, mark);
                }
            },
            Stmt::Match { arms, .. } => {
                for (_, body) in arms {
                    let mark = undo.len();
                    walk_always_target_checks(timeline, body, locals, undo, reported, diagnostics);
                    restore_scoped_locals(locals, undo, mark);
                }
            },
            Stmt::ForLoop {
                var,
                index_var,
                body,
                ..
            } => {
                let mark = undo.len();
                match var {
                    crate::ast::LoopPattern::Single(name) => {
                        push_scoped_local(locals, undo, name);
                    },
                    crate::ast::LoopPattern::Tuple(names) => {
                        for name in names {
                            push_scoped_local(locals, undo, name);
                        }
                    },
                }
                if let Some(idx) = index_var {
                    push_scoped_local(locals, undo, idx);
                }
                walk_always_target_checks(timeline, body, locals, undo, reported, diagnostics);
                restore_scoped_locals(locals, undo, mark);
            },
            Stmt::Block { body, .. } | Stmt::Always { body, .. } => {
                let mark = undo.len();
                walk_always_target_checks(timeline, body, locals, undo, reported, diagnostics);
                restore_scoped_locals(locals, undo, mark);
            },
            _ => {},
        }
    }
}

/// Suggest the closest known actor path for an unresolved `always` target.
///
/// Prefers stripping leading component prefixes (e.g. `frame.split.blade_a` ->
/// `blade_a` when slot expansion promoted `blade_a` to top level), falling back
/// to [`crate::timeline::lookup::best_path_suggestion`].
fn best_always_target_suggestion(
    target_key: &str,
    world: &crate::timeline::World,
) -> (Option<String>, bool) {
    let mut rest = target_key;
    while let Some((_, suffix)) = rest.split_once('.') {
        let segments: smallvec::SmallVec<[&str; 4]> = suffix.split('.').collect();
        if let Some(resolved) = world.resolve_path(&segments) {
            return (Some(resolved), true);
        }
        rest = suffix;
    }
    (
        crate::timeline::lookup::best_path_suggestion(target_key, world.tracks.keys())
            .map(str::to_owned),
        false,
    )
}
