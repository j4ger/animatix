//! Build-time authoring, runtime assignment, forward-reference finalization,
//! and cycle detection for declarative relative layout.

use std::collections::{BTreeMap, BTreeSet};

use super::PendingRelativeBinding;
use crate::ast::{Expr, Property, Span};
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use crate::timeline::assignments::AssignmentPlan;
use crate::timeline::lookup::{
    evaluate_expr_with_lookup_diagnostic, parse_actor_ref_literal,
    parse_numeric_vec2_with_lookup_diagnostic,
};
use crate::timeline::position::{
    mark_track_manual_position, preserve_discrete_position_state_before,
    resolve_position_binding_with_lookup_diagnostic, set_track_position_binding,
};
use crate::timeline::property_track::{Easing, TrackAccessor};
use crate::timeline::{
    EntityId, Environment, PositionBinding, RelativeEdge, Timeline, Value, evaluate_expr,
};

/// True when `name` is one of `above`, `below`, `left_of`, `right_of`.
fn is_relative_placement_prop(name: &str) -> bool {
    RelativeEdge::from_prop_name(name).is_some()
}

/// True when any property in `props` declares declarative relative placement.
pub(crate) fn has_relative_placement_prop(props: &[Property]) -> bool {
    props.iter().any(|p| is_relative_placement_prop(&p.name))
}

/// Matches `at: <target>.<edge>, anchor: <opposite>` in 2D and returns the
/// target expression plus the equivalent `RelativeEdge` for dynamic tracking.
fn parse_target_edge_pair(at_expr: &Expr, anchor_expr: &Expr) -> Option<(Expr, RelativeEdge)> {
    let own_anchor = match anchor_expr {
        Expr::Ident(s) | Expr::Str(s) => s.as_str(),
        _ => return None,
    };
    let (target_expr, field) = match at_expr {
        Expr::Field(base, field) => ((**base).clone(), field.as_str()),
        Expr::Path(parts) if parts.len() >= 2 => {
            let field = parts.last()?.as_str();
            let prefix = &parts[..parts.len() - 1];
            let target = if prefix.len() == 1 {
                Expr::Ident(prefix[0].clone())
            } else {
                Expr::Path(prefix.to_vec())
            };
            (target, field)
        },
        _ => return None,
    };
    if matches!(&target_expr, Expr::Ident(name) if name == "scene") {
        return None;
    }
    let edge = match (field, own_anchor) {
        ("top", "bottom") => RelativeEdge::Above,
        ("bottom", "top") => RelativeEdge::Below,
        ("left", "right") => RelativeEdge::LeftOf,
        ("right", "left") => RelativeEdge::RightOf,
        _ => return None,
    };
    Some((target_expr, edge))
}

fn parse_relative_gap(
    expr: &Expr,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
) -> f32 {
    match evaluate_expr_with_lookup_diagnostic(expr, env, diagnostics, subject) {
        Some(Value::Num(n)) if n.is_finite() => n as f32,
        Some(other) => {
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    format!("'{subject}' expects a finite number, got {other:?}"),
                )
                .with_subject(subject),
            );
            0.0
        },
        None => 0.0, // eval diagnostic already reported
    }
}

fn resolve_indexed_actor_label(expr: &Expr, env: &Environment) -> Option<String> {
    let Expr::Index(base, idx) = expr else {
        return None;
    };
    let index = match evaluate_expr(idx, env) {
        Ok(Value::Num(n)) if n.is_finite() && n >= 0.0 && n.trunc() == n => n as usize,
        _ => return None,
    };
    let base_label = match evaluate_expr(base, env) {
        Ok(Value::ActorRef(actor)) => actor.label().to_string(),
        _ => parse_actor_ref_literal(base)?,
    };
    Some(crate::ast::array_actor_label(&base_label, index))
}

impl Timeline {
    /// Resolve a target expression (`row`, `panel.card`, `cards[0]`, or a `let`
    /// actor binding) into an actor label string.
    fn resolve_relative_target_label(
        &self,
        expr: &Expr,
        env: &Environment,
        diagnostics: &mut Vec<Diagnostic>,
        subject: &str,
        span: Option<Span>,
    ) -> Option<String> {
        if let Ok(Value::ActorRef(actor)) = evaluate_expr(expr, env) {
            return Some(actor.label().to_string());
        }
        if let Some(indexed) = resolve_indexed_actor_label(expr, env) {
            return Some(indexed);
        }
        if let Expr::Ident(name) = expr
            && !self.world.tracks.contains_key(name)
            && let Some(val) = env.get(name)
            && !matches!(val, Value::ActorRef(_) | Value::Str(_))
        {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    format!("'{subject}' expects an actor reference, got {val:?}"),
                )
                .with_subject(subject)
                .with_ast_span(span),
            );
            return None;
        }
        if let Some(name) = parse_actor_ref_literal(expr)
            && !name.is_empty()
        {
            return Some(name);
        }
        let got = evaluate_expr(expr, env)
            .map(|v| format!("{v:?}"))
            .unwrap_or_else(|_| "<invalid expression>".to_string());
        diagnostics.push(
            Diagnostic::error(
                DiagnosticCode::InvalidPropertyValue,
                DiagnosticPhase::Build,
                format!("'{subject}' expects an actor target, got {got}"),
            )
            .with_subject(subject)
            .with_ast_span(span),
        );
        None
    }

    /// Look up an actor label or hierarchical dotted path in `World`.
    pub(crate) fn resolve_relative_target_entity(&self, target_label: &str) -> Option<EntityId> {
        if let Some(id) = self.world.get_id(target_label) {
            return Some(id);
        }
        let segments: Vec<&str> = target_label.split('.').collect();
        self.world
            .resolve_path(&segments)
            .and_then(|resolved| self.world.get_id(&resolved))
    }

    /// Unified declaration position-binding resolver covering `at`/`position`,
    /// `anchor`, `offset`, and declarative relative placement
    /// (`above`/`below`/`left_of`/`right_of` + `gap`).
    pub(crate) fn resolve_declaration_position_binding(
        &mut self,
        label: &str,
        props: &[Property],
        eval_env: &Environment,
        time_ms: u64,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Option<(PositionBinding, Option<[f32; 2]>)> {
        let mut at_expr: Option<&Expr> = None;
        let mut anchor_expr: Option<&Expr> = None;
        let mut offset_expr: Option<&Expr> = None;
        let mut gap_expr: Option<&Expr> = None;
        let mut relative_props: Vec<(RelativeEdge, &Property)> = Vec::new();

        for prop in props {
            if let Some(edge) = RelativeEdge::from_prop_name(&prop.name) {
                relative_props.push((edge, prop));
            } else {
                match prop.name.as_str() {
                    "at" | "position" => at_expr = Some(&prop.value),
                    "anchor" => anchor_expr = Some(&prop.value),
                    "offset" => offset_expr = Some(&prop.value),
                    "gap" => gap_expr = Some(&prop.value),
                    _ => {}, // Non-position properties are handled by other declaration passes.
                }
            }
        }

        if relative_props.is_empty() {
            if let (Some(at_e), Some(anc_e)) = (at_expr, anchor_expr)
                && let Some((target_expr, edge)) = parse_target_edge_pair(at_e, anc_e)
            {
                let offset = offset_expr
                    .and_then(|expr| {
                        parse_numeric_vec2_with_lookup_diagnostic(
                            expr,
                            eval_env,
                            diagnostics,
                            label,
                        )
                    })
                    .unwrap_or([0.0, 0.0]);
                let subject = format!("{label}.at");
                let target_label = self.resolve_relative_target_label(
                    &target_expr,
                    eval_env,
                    diagnostics,
                    &subject,
                    None,
                )?;
                if target_label == label {
                    diagnostics.push(
                        Diagnostic::error(
                            DiagnosticCode::InvalidPropertyValue,
                            DiagnosticPhase::Build,
                            format!(
                                "Actor '{label}' cannot be placed relative to itself via `at`."
                            ),
                        )
                        .with_subject(&subject),
                    );
                    return None;
                }
                if let Some(target) = self.resolve_relative_target_entity(&target_label) {
                    if self.world.get_id(label) == Some(target) {
                        diagnostics.push(
                            Diagnostic::error(
                                DiagnosticCode::InvalidPropertyValue,
                                DiagnosticPhase::Build,
                                format!(
                                    "Actor '{label}' cannot be placed relative to itself via `at`."
                                ),
                            )
                            .with_subject(&subject),
                        );
                        return None;
                    }
                    return Some((
                        PositionBinding::RelativeTo {
                            target,
                            edge,
                            gap: 0.0,
                            offset,
                        },
                        None,
                    ));
                }
                self.pending_relative_bindings.push(PendingRelativeBinding {
                    owner_label: label.to_string(),
                    target_label,
                    edge,
                    gap: 0.0,
                    offset,
                    t_start_ms: time_ms,
                    t_end_ms: time_ms,
                    easing: Easing::Linear,
                    is_assignment: false,
                    subject,
                    span: None,
                });
                return Some((PositionBinding::Absolute, None));
            }
            return resolve_position_binding_with_lookup_diagnostic(
                at_expr,
                anchor_expr,
                offset_expr,
                eval_env,
                diagnostics,
                label,
            );
        }

        let (edge, rel_prop) = *relative_props.last().expect("non-empty relative_props");
        if relative_props.len() > 1 {
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::ConflictingPositionBinding,
                    DiagnosticPhase::Build,
                    format!(
                        "Multiple relative placement properties on '{label}'; `{}` takes precedence.",
                        edge.as_str()
                    ),
                )
                .with_subject(label),
            );
        }
        if at_expr.is_some() || anchor_expr.is_some() {
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::ConflictingPositionBinding,
                    DiagnosticPhase::Build,
                    format!(
                        "`{}` and `at`/`anchor` both specify position for '{label}'; `{}` takes precedence.",
                        edge.as_str(),
                        edge.as_str()
                    ),
                )
                .with_subject(label),
            );
        }

        let offset = offset_expr
            .and_then(|expr| {
                parse_numeric_vec2_with_lookup_diagnostic(expr, eval_env, diagnostics, label)
            })
            .unwrap_or([0.0, 0.0]);
        let gap = gap_expr
            .map(|expr| parse_relative_gap(expr, eval_env, diagnostics, &format!("{label}.gap")))
            .unwrap_or(0.0);
        let subject = format!("{label}.{}", edge.as_str());
        let target_label = self.resolve_relative_target_label(
            &rel_prop.value,
            eval_env,
            diagnostics,
            &subject,
            None,
        )?;

        if target_label == label {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    format!(
                        "Actor '{label}' cannot be placed relative to itself via `{}`.",
                        edge.as_str()
                    ),
                )
                .with_subject(&subject),
            );
            return None;
        }

        if let Some(target) = self.resolve_relative_target_entity(&target_label) {
            if self.world.get_id(label) == Some(target) {
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::InvalidPropertyValue,
                        DiagnosticPhase::Build,
                        format!(
                            "Actor '{label}' cannot be placed relative to itself via `{}`.",
                            edge.as_str()
                        ),
                    )
                    .with_subject(&subject),
                );
                return None;
            }
            return Some((
                PositionBinding::RelativeTo {
                    target,
                    edge,
                    gap,
                    offset,
                },
                None,
            ));
        }

        self.pending_relative_bindings.push(PendingRelativeBinding {
            owner_label: label.to_string(),
            target_label,
            edge,
            gap,
            offset,
            t_start_ms: time_ms,
            t_end_ms: time_ms,
            easing: Easing::Linear,
            is_assignment: false,
            subject,
            span: None,
        });
        None
    }

    /// Execute a runtime assignment `actor.above = target [dur, ease]`, etc.
    pub(crate) fn assign_relative_position(
        &mut self,
        plan: &AssignmentPlan,
        edge: RelativeEdge,
        value: &Expr,
        span: Option<Span>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let Some(target_label) = self.resolve_relative_target_label(
            value,
            &plan.eval_env,
            diagnostics,
            &plan.subject,
            span,
        ) else {
            return;
        };

        if target_label == plan.target_key {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    format!(
                        "Actor '{}' cannot be placed relative to itself via `{}`.",
                        plan.target_key,
                        edge.as_str()
                    ),
                )
                .with_subject(&plan.subject)
                .with_ast_span(span),
            );
            return;
        }

        let has_pending =
            self.pending_relative_bindings.iter().any(|p| p.owner_label == plan.target_key);
        let (gap, offset) = if has_pending {
            self.pending_relative_bindings
                .iter()
                .rev()
                .find(|p| p.owner_label == plan.target_key)
                .map_or((0.0, [0.0, 0.0]), |p| (p.gap, p.offset))
        } else {
            let current = self
                .world
                .geometry(plan.track_id)
                .position_binding
                .get(plan.t_start_ms, PositionBinding::Absolute);
            match current {
                PositionBinding::RelativeTo { gap, offset, .. } => (gap, offset),
                _ => (0.0, [0.0, 0.0]),
            }
        };

        if !has_pending && let Some(target) = self.resolve_relative_target_entity(&target_label) {
            if target == plan.track_id {
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::InvalidPropertyValue,
                        DiagnosticPhase::Build,
                        format!(
                            "Actor '{}' cannot be placed relative to itself via `{}`.",
                            plan.target_key,
                            edge.as_str()
                        ),
                    )
                    .with_subject(&plan.subject)
                    .with_ast_span(span),
                );
                return;
            }
            let binding = PositionBinding::RelativeTo {
                target,
                edge,
                gap,
                offset,
            };
            self.write_relative_binding_track(
                plan.track_id,
                binding,
                plan.t_start_ms,
                plan.t_end_ms,
                plan.easing,
            );
            return;
        }

        self.pending_relative_bindings.push(PendingRelativeBinding {
            owner_label: plan.target_key.clone(),
            target_label,
            edge,
            gap,
            offset,
            t_start_ms: plan.t_start_ms,
            t_end_ms: plan.t_end_ms,
            easing: plan.easing,
            is_assignment: true,
            subject: plan.subject.clone(),
            span,
        });
    }

    /// Update `gap` on an actor currently positioned via `PositionBinding::RelativeTo`
    /// when the actor is not itself a container/chart/legend that owns `gap`.
    pub(crate) fn assign_relative_gap(
        &mut self,
        plan: &AssignmentPlan,
        value: &Expr,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> bool {
        let plan_caps = self.world.caps(plan.track_id);
        if self.world.container_layout.contains(plan.track_id)
            || plan_caps.is_layout_container()
            || plan_caps.legend_host
            || plan_caps.plot == Some(animatix_core::caps::PlotKind::BarChart)
        {
            return false;
        }
        if let Some(prev) = self
            .pending_relative_bindings
            .iter()
            .rev()
            .find(|p| p.owner_label == plan.target_key)
            .cloned()
        {
            let new_gap = parse_relative_gap(value, &plan.eval_env, diagnostics, &plan.subject);
            self.pending_relative_bindings.push(PendingRelativeBinding {
                owner_label: plan.target_key.clone(),
                target_label: prev.target_label,
                edge: prev.edge,
                gap: new_gap,
                offset: prev.offset,
                t_start_ms: plan.t_start_ms,
                t_end_ms: plan.t_end_ms,
                easing: plan.easing,
                is_assignment: true,
                subject: plan.subject.clone(),
                span: None,
            });
            return true;
        }
        let current = self
            .world
            .geometry(plan.track_id)
            .position_binding
            .get(plan.t_start_ms, PositionBinding::Absolute);
        if let PositionBinding::RelativeTo {
            target,
            edge,
            offset,
            ..
        } = current
        {
            let new_gap = parse_relative_gap(value, &plan.eval_env, diagnostics, &plan.subject);
            let binding = PositionBinding::RelativeTo {
                target,
                edge,
                gap: new_gap,
                offset,
            };
            self.write_relative_binding_track(
                plan.track_id,
                binding,
                plan.t_start_ms,
                plan.t_end_ms,
                plan.easing,
            );
            return true;
        }
        false
    }

    fn write_relative_binding_track(
        &mut self,
        id: EntityId,
        binding: PositionBinding,
        t_start_ms: u64,
        t_end_ms: u64,
        easing: Easing,
    ) {
        let geometry = std::sync::Arc::make_mut(&mut self.world).geometry.get_mut(id);
        mark_track_manual_position(geometry, t_start_ms);
        if t_end_ms > t_start_ms {
            let start_binding =
                geometry.position_binding.get(t_start_ms, PositionBinding::Absolute);
            geometry.position_binding.ensure(PositionBinding::Absolute).add_keyframe(
                t_start_ms,
                start_binding,
                Easing::Linear,
            );
            geometry
                .position_binding
                .ensure(PositionBinding::Absolute)
                .add_keyframe(t_end_ms, binding, easing);
        } else {
            preserve_discrete_position_state_before(geometry, t_start_ms);
            set_track_position_binding(geometry, t_start_ms, binding);
        }
    }

    /// Resolve deferred forward-referenced relative bindings and check the
    /// entire scene for relative-layout dependency cycles.
    pub(crate) fn finalize_relative_bindings(&mut self, diagnostics: &mut Vec<Diagnostic>) {
        let pending = std::mem::take(&mut self.pending_relative_bindings);
        for item in pending {
            let Some(owner_id) = self.world.get_id(&item.owner_label) else {
                continue;
            };
            let Some(target_id) = self.resolve_relative_target_entity(&item.target_label) else {
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::UnknownTargetPath,
                        DiagnosticPhase::Build,
                        format!(
                            "Relative placement '{}' refers to unknown actor '{}'.",
                            item.subject, item.target_label
                        ),
                    )
                    .with_subject(&item.subject)
                    .with_ast_span(item.span),
                );
                continue;
            };
            if target_id == owner_id {
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::InvalidPropertyValue,
                        DiagnosticPhase::Build,
                        format!(
                            "Actor '{}' cannot be placed relative to itself via `{}`.",
                            item.owner_label,
                            item.edge.as_str()
                        ),
                    )
                    .with_subject(&item.subject)
                    .with_ast_span(item.span),
                );
                continue;
            }
            let binding = PositionBinding::RelativeTo {
                target: target_id,
                edge: item.edge,
                gap: item.gap,
                offset: item.offset,
            };
            if item.is_assignment {
                self.write_relative_binding_track(
                    owner_id,
                    binding,
                    item.t_start_ms,
                    item.t_end_ms,
                    item.easing,
                );
            } else {
                let geometry = std::sync::Arc::make_mut(&mut self.world).geometry.get_mut(owner_id);
                preserve_discrete_position_state_before(geometry, item.t_start_ms);
                set_track_position_binding(geometry, item.t_start_ms, binding);
                mark_track_manual_position(geometry, item.t_start_ms);
            }
        }
        self.detect_relative_layout_cycles(diagnostics);
    }

    fn detect_relative_layout_cycles(&self, diagnostics: &mut Vec<Diagnostic>) {
        let mut edges: BTreeMap<EntityId, BTreeSet<EntityId>> = BTreeMap::new();
        for (_, id) in self.world.tracks.iter() {
            let Some(track) = self.world.geometry(id).position_binding.as_ref() else {
                continue;
            };
            if let PositionBinding::RelativeTo { target, .. } = track.default_value {
                edges.entry(id).or_default().insert(target);
            }
            for (binding, _) in track.keyframes.values() {
                if let PositionBinding::RelativeTo { target, .. } = *binding {
                    edges.entry(id).or_default().insert(target);
                }
            }
        }
        if edges.is_empty() {
            return;
        }

        // 0 = unvisited, 1 = on current DFS stack, 2 = completed
        let mut color: BTreeMap<EntityId, u8> = BTreeMap::new();
        let mut stack: Vec<EntityId> = Vec::new();
        let mut reported: BTreeSet<Vec<EntityId>> = BTreeSet::new();

        fn dfs(
            timeline: &Timeline,
            node: EntityId,
            edges: &BTreeMap<EntityId, BTreeSet<EntityId>>,
            color: &mut BTreeMap<EntityId, u8>,
            stack: &mut Vec<EntityId>,
            reported: &mut BTreeSet<Vec<EntityId>>,
            diagnostics: &mut Vec<Diagnostic>,
        ) {
            color.insert(node, 1);
            stack.push(node);
            if let Some(neighbors) = edges.get(&node) {
                for &next in neighbors {
                    match color.get(&next).copied().unwrap_or(0) {
                        0 => dfs(timeline, next, edges, color, stack, reported, diagnostics),
                        1 => {
                            if let Some(pos) = stack.iter().position(|&n| n == next) {
                                let cycle = &stack[pos..];
                                let mut canonical = cycle.to_vec();
                                if let Some((min_idx, _)) =
                                    canonical.iter().enumerate().min_by_key(|(_, id)| **id)
                                {
                                    canonical.rotate_left(min_idx);
                                }
                                if reported.insert(canonical) {
                                    let mut labels: Vec<&str> = cycle
                                        .iter()
                                        .map(|&id| timeline.world.label(id).unwrap_or("?"))
                                        .collect();
                                    labels.push(timeline.world.label(next).unwrap_or("?"));
                                    let subject = timeline.world.label(next).unwrap_or("");
                                    diagnostics.push(
                                        Diagnostic::error(
                                            DiagnosticCode::InvalidPropertyValue,
                                            DiagnosticPhase::Build,
                                            format!(
                                                "Cyclic relative placement detected: {}.",
                                                labels.join(" -> ")
                                            ),
                                        )
                                        .with_subject(subject),
                                    );
                                }
                            }
                        },
                        _ => {}, // Already fully explored.
                    }
                }
            }
            stack.pop();
            color.insert(node, 2);
        }

        let nodes: Vec<EntityId> = edges.keys().copied().collect();
        for node in nodes {
            if color.get(&node).copied().unwrap_or(0) == 0 {
                dfs(self, node, &edges, &mut color, &mut stack, &mut reported, diagnostics);
            }
        }
    }
}
