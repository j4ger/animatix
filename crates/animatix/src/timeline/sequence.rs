use super::{
    Diagnostic, DiagnosticCode, DiagnosticPhase, Modifier, ParsedStaggerModifiers, StaggerMetric,
    StaggerOrigin, Stmt, Timeline, TrackAccessor, parse_stagger_modifiers,
    push_unsupported_stagger_statement_diagnostic, sequence_stmt_kind,
};

impl Timeline {
    pub(super) fn sequence_statement_span_ms(&self, stmt: &Stmt) -> Option<f64> {
        crate::timeline::plan_lowerer::statement_span_ms(stmt, &self.env)
            .map(|span| span * self.plan_clock_rate)
    }

    pub(super) fn process_sequence(
        &mut self,
        time_ms: f64,
        body: &[Stmt],
        parent_label: Option<&str>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let mut cursor_time_ms = time_ms;

        for stmt in body {
            if let Stmt::Block {
                body: block_body,
                instance_scope,
                span,
            } = stmt
            {
                let Some(block_span) = self.sequence_statement_span_ms(stmt) else {
                    diagnostics.push(
                        Diagnostic::error(
                            DiagnosticCode::UnsupportedSequenceStatement,
                            DiagnosticPhase::Build,
                            "Cannot determine the extent of a function call in this sequence; use fixed iterable/time literals or move the call outside the sequence.",
                        )
                        .with_subject("sequence"),
                    );
                    continue;
                };
                // Function-call blocks sequence their internal statements
                // back-to-back, preserving the pre-expansion timing.
                self.process_block_stmt(
                    block_body,
                    instance_scope.as_ref(),
                    *span,
                    cursor_time_ms,
                    parent_label,
                    diagnostics,
                    true,
                );
                cursor_time_ms += block_span;
                continue;
            }
            let Some(span_ms) = self.sequence_statement_span_ms(stmt) else {
                diagnostics.push(
                    Diagnostic::error(
                        DiagnosticCode::UnsupportedSequenceStatement,
                        DiagnosticPhase::Build,
                        match sequence_stmt_kind(stmt) {
                            "actor declaration" => "Sequence blocks do not support actor declarations. Declare actors before the composition block, then reference them inside.".to_string(),
                            kind => format!(
                                "Sequence blocks support only actions and assignments; '{kind}' is not supported."
                            ),
                        },
                    )
                    .with_subject("sequence"),
                );
                continue;
            };

            self.process_body(
                cursor_time_ms,
                std::slice::from_ref(stmt),
                parent_label,
                diagnostics,
            );
            cursor_time_ms += span_ms;
        }
    }

    pub(super) fn process_stagger(
        &mut self,
        time_ms: f64,
        modifiers: &[Modifier],
        body: &[Stmt],
        parent_label: Option<&str>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let Some(parsed) = parse_stagger_modifiers(modifiers, diagnostics) else {
            return;
        };

        let delays = self.compute_stagger_delays(&parsed, body, time_ms);

        for (index, stmt) in body.iter().enumerate() {
            let stagger_time_ms = time_ms + delays[index] * self.plan_clock_rate;
            if matches!(stmt, Stmt::Block { .. }) {
                self.process_body(
                    stagger_time_ms,
                    std::slice::from_ref(stmt),
                    parent_label,
                    diagnostics,
                );
                continue;
            }
            let Some(_) = self.sequence_statement_span_ms(stmt) else {
                push_unsupported_stagger_statement_diagnostic(
                    diagnostics,
                    sequence_stmt_kind(stmt),
                );
                continue;
            };

            self.process_body(
                stagger_time_ms,
                std::slice::from_ref(stmt),
                parent_label,
                diagnostics,
            );
        }
    }

    pub(super) fn compute_stagger_delays(
        &self,
        parsed: &ParsedStaggerModifiers,
        body: &[Stmt],
        time_ms: f64,
    ) -> Vec<f64> {
        let n = body.len();
        if n == 0 {
            return Vec::new();
        }

        let Some(ref origin) = parsed.from else {
            return (0..n).map(|i| i as f64 * parsed.interval_ms).collect();
        };

        let mut positions: Vec<Option<[f64; 2]>> = Vec::with_capacity(n);
        for stmt in body {
            let pos_opt = self.statement_target_actor(stmt).and_then(|label| {
                self.world.get_id(&label).map(|id| {
                    let geometry = self.world.geometry(id);
                    let pos = geometry.position.get(time_ms as u64, [0.0, 0.0]);
                    let size = geometry.size.get(time_ms as u64, [0.0, 0.0]);
                    [
                        pos[0] as f64 + size[0] as f64 * 0.5,
                        pos[1] as f64 + size[1] as f64 * 0.5,
                    ]
                })
            });
            positions.push(pos_opt);
        }

        let valid_positions: Vec<[f64; 2]> = positions.iter().filter_map(|p| *p).collect();
        if valid_positions.is_empty() {
            return (0..n).map(|i| i as f64 * parsed.interval_ms).collect();
        }

        let mut min_x = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut min_y = f64::INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        for [x, y] in &valid_positions {
            min_x = min_x.min(*x);
            max_x = max_x.max(*x);
            min_y = min_y.min(*y);
            max_y = max_y.max(*y);
        }

        let ref_pt = match origin {
            StaggerOrigin::Center => [(min_x + max_x) * 0.5, (min_y + max_y) * 0.5],
            StaggerOrigin::TopLeft => [min_x, min_y],
            StaggerOrigin::Point(pt) => *pt,
        };

        let mut items = Vec::with_capacity(n);
        for (i, pos_opt) in positions.iter().enumerate() {
            let dist = match pos_opt {
                Some([x, y]) => match parsed.metric {
                    StaggerMetric::Euclidean => (x - ref_pt[0]).hypot(y - ref_pt[1]),
                    StaggerMetric::Manhattan => (x - ref_pt[0]).abs() + (y - ref_pt[1]).abs(),
                },
                None => 1e9 + i as f64,
            };
            items.push((i, dist));
        }

        items.sort_by(|a, b| {
            a.1.partial_cmp(&b.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.0.cmp(&b.0))
        });

        let mut ring = 0;
        let mut prev_dist: Option<f64> = None;
        let mut delays = vec![0.0; n];

        for (idx, dist) in items {
            if let Some(prev) = prev_dist
                && (dist - prev).abs() > 0.5
            {
                ring += 1;
            }
            prev_dist = Some(dist);
            delays[idx] = ring as f64 * parsed.interval_ms;
        }

        delays
    }

    fn statement_target_actor(&self, stmt: &Stmt) -> Option<String> {
        match stmt {
            Stmt::Expr {
                expr, modifiers, ..
            } => {
                let merged = animatix_syntax::call_modifiers::merge_call_modifiers_best_effort(
                    expr, modifiers,
                );
                let value = crate::timeline::evaluate_expr(&merged, &self.env).ok()?;
                match value {
                    crate::timeline::Value::TimelinePlan(plan) => {
                        plan.ops().iter().find_map(|op| match op {
                            crate::timeline::PlanOp::Builtin(call) => {
                                call.args.iter().find_map(|(name, value)| match name.as_str() {
                                    "target" | "targets" | "a" | "b" => first_actor_label(value),
                                    _ => None,
                                })
                            },
                            _ => None,
                        })
                    },
                    _ => None,
                }
            },
            Stmt::Assignment { target, .. } => {
                let key = crate::timeline::assignment_target_key(target);
                if key.is_empty() { None } else { Some(key) }
            },
            Stmt::Block { body, .. } => {
                body.iter().find_map(|stmt| self.statement_target_actor(stmt))
            },
            _ => None,
        }
    }
}

/// First actor label reachable from a `target`/`targets` argument value.
/// A multi-target call stores a list, so stagger ordering uses its first actor.
fn first_actor_label(value: &crate::timeline::Value) -> Option<String> {
    match value {
        crate::timeline::Value::ActorRef(actor) => Some(actor.label().to_string()),
        crate::timeline::Value::List(items) => items.iter().find_map(first_actor_label),
        _ => None,
    }
}
