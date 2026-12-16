//! Broadcast assignment expansion: `arr[*]` and `arr[start..=end]` targets.
//!
//! Broadcast segments address every declared actor-array element at build time,
//! so each concrete element is lowered through the ordinary assignment pipeline
//! (preserving operator, value, timing modifiers and easing).

use super::*;
use crate::ast::{AssignOp, Expr, Modifier, Span, TargetSegment};

impl Timeline {
    /// Expand a target containing a `[*]` or `[start..=end]` segment into one
    /// concrete target per addressed element and lower each assignment.
    pub(in crate::timeline) fn process_broadcast_assignment(
        &mut self,
        target: &[TargetSegment],
        property: &str,
        op: AssignOp,
        value: &Expr,
        modifiers: &[Modifier],
        easing: Option<Easing>,
        time_ms: f64,
        span: Option<Span>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let eval_env = self.build_eval_env(time_ms as u64);
        let Some(expanded) = self.expand_broadcast_targets(target, &eval_env, span, diagnostics)
        else {
            return;
        };
        for concrete in expanded {
            if let Some(label) = self.resolve_hierarchical_target(&concrete)
                && let Some(id) = self.world.get_id(&label)
            {
                self.warn_if_inapplicable_property_write(id, &label, property, span, diagnostics);
            }
            self.process_assignment_statement(
                &concrete,
                property,
                op,
                value,
                modifiers,
                easing,
                time_ms,
                span,
                diagnostics,
            );
        }
    }

    /// One concrete target path per addressed element. `None` when a broadcast
    /// segment cannot be expanded; the diagnostic explaining why was pushed.
    fn expand_broadcast_targets(
        &self,
        target: &[TargetSegment],
        eval_env: &Environment,
        span: Option<Span>,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Option<Vec<Vec<TargetSegment>>> {
        let mut expanded: Vec<Vec<TargetSegment>> = vec![Vec::new()];
        for segment in target {
            match segment {
                TargetSegment::Static(_) | TargetSegment::Indexed { .. } => {
                    for path in &mut expanded {
                        path.push(segment.clone());
                    }
                },
                TargetSegment::Wildcard { base } => {
                    expanded = self.expand_array_segment(
                        expanded,
                        base,
                        None,
                        eval_env,
                        span,
                        diagnostics,
                    )?;
                },
                TargetSegment::Slice { base, start, end } => {
                    expanded = self.expand_array_segment(
                        expanded,
                        base,
                        Some((start, end)),
                        eval_env,
                        span,
                        diagnostics,
                    )?;
                },
            }
        }
        Some(expanded)
    }

    /// Cross each already-expanded path prefix with the addressed indices of one
    /// array segment. `range` is `None` for `[*]`.
    fn expand_array_segment(
        &self,
        expanded: Vec<Vec<TargetSegment>>,
        base: &str,
        range: Option<(&Expr, &Expr)>,
        eval_env: &Environment,
        span: Option<Span>,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Option<Vec<Vec<TargetSegment>>> {
        let mut result = Vec::new();
        for path in expanded {
            let prefix = path.iter().map(TargetSegment::label_str).collect::<Vec<_>>().join(".");
            let declared = self.declared_array_indices(&prefix, base);
            let indices = match range {
                None => {
                    if declared.is_empty() {
                        diagnostics.push(
                            Diagnostic::error(
                                DiagnosticCode::InvalidAssignmentTarget,
                                DiagnosticPhase::Build,
                                format!(
                                    "`{base}[*]` has no declared elements; declare actors such as `{base}[0]: ...` before broadcasting over them"
                                ),
                            )
                            .with_ast_span(span)
                            .with_subject(base),
                        );
                        return None;
                    }
                    declared
                },
                Some((start, end)) => {
                    self.slice_indices(base, start, end, &declared, eval_env, span, diagnostics)?
                },
            };
            for index in indices {
                let mut path = path.clone();
                path.push(TargetSegment::Static(crate::ast::array_actor_label(base, index)));
                result.push(path);
            }
        }
        Some(result)
    }

    /// Validate an inclusive slice against the declared array elements, returning
    /// the indices to address. Reports evaluation, ordering and bounds errors.
    fn slice_indices(
        &self,
        base: &str,
        start: &Expr,
        end: &Expr,
        declared: &[usize],
        eval_env: &Environment,
        span: Option<Span>,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Option<Vec<usize>> {
        let start = evaluate_slice_bound(base, start, "start", eval_env, span, diagnostics)?;
        let end = evaluate_slice_bound(base, end, "end", eval_env, span, diagnostics)?;
        if start > end {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidAssignmentTarget,
                    DiagnosticPhase::Build,
                    format!(
                        "`{base}[{start}..={end}]` is an inverted range; the slice start must be less than or equal to its end"
                    ),
                )
                .with_ast_span(span)
                .with_subject(base),
            );
            return None;
        }
        if declared.is_empty() {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidAssignmentTarget,
                    DiagnosticPhase::Build,
                    format!(
                        "`{base}[{start}..={end}]` has no declared elements; declare actors such as `{base}[0]: ...` before slicing them"
                    ),
                )
                .with_ast_span(span)
                .with_subject(base),
            );
            return None;
        }
        let missing: Vec<usize> =
            (start..=end).filter(|index| declared.binary_search(index).is_err()).collect();
        if !missing.is_empty() {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidAssignmentTarget,
                    DiagnosticPhase::Build,
                    format!(
                        "`{base}[{start}..={end}]` addresses undeclared elements {missing:?}; declared indices are {declared:?}"
                    ),
                )
                .with_ast_span(span)
                .with_subject(base),
            );
            return None;
        }
        Some((start..=end).collect())
    }

    /// Every declared array-element index of `base` under the static label
    /// prefix, ascending. Nested labels such as `base__0.child` are not array
    /// elements; suffixes with leading zeros are not canonical and are ignored.
    /// A component scope may flatten child labels, so an empty prefixed match
    /// falls back to the bare `base__n` labels.
    fn declared_array_indices(&self, prefix: &str, base: &str) -> Vec<usize> {
        let mut indices = self.collect_array_indices(prefix, base);
        if indices.is_empty() && !prefix.is_empty() {
            indices = self.collect_array_indices("", base);
        }
        indices
    }

    fn collect_array_indices(&self, prefix: &str, base: &str) -> Vec<usize> {
        let label_prefix = if prefix.is_empty() {
            format!("{base}__")
        } else {
            format!("{prefix}.{base}__")
        };
        let mut indices: Vec<usize> = self
            .world
            .views()
            .filter_map(|view| canonical_array_suffix(view.label(), &label_prefix))
            .collect();
        indices.sort_unstable();
        indices.dedup();
        indices
    }
}

/// Parse `label` as `{prefix}{index}` where `index` is a canonical non-negative
/// decimal integer (no leading zeros).
fn canonical_array_suffix(label: &str, prefix: &str) -> Option<usize> {
    let suffix = label.strip_prefix(prefix)?;
    if suffix.is_empty()
        || !suffix.bytes().all(|byte| byte.is_ascii_digit())
        || (suffix.len() > 1 && suffix.starts_with('0'))
    {
        return None;
    }
    suffix.parse().ok()
}

/// Evaluate a slice bound as a non-negative integer index.
fn evaluate_slice_bound(
    base: &str,
    bound: &Expr,
    role: &str,
    eval_env: &Environment,
    span: Option<Span>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<usize> {
    let value = crate::timeline::lookup::evaluate_expr_with_lookup_diagnostic(
        bound,
        eval_env,
        diagnostics,
        base,
    )?;
    match value {
        Value::Num(n) if n.is_finite() && n >= 0.0 && n == n.floor() => Some(n as usize),
        Value::Num(n) => {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidAssignmentTarget,
                    DiagnosticPhase::Build,
                    format!(
                        "`{base}[start..=end]` {role} bound must be a non-negative integer, got {n}"
                    ),
                )
                .with_ast_span(span)
                .with_subject(base),
            );
            None
        },
        other => {
            diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidAssignmentTarget,
                    DiagnosticPhase::Build,
                    format!("`{base}[start..=end]` {role} bound must be a number, got {other:?}"),
                )
                .with_ast_span(span)
                .with_subject(base),
            );
            None
        },
    }
}
