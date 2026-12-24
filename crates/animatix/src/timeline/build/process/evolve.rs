//! Walk-time registration and indexed-component specialization for `evolve` blocks.

use std::collections::HashMap;

use super::*;
use crate::ast::{Modifier, Span, Stmt};
use crate::timeline::evolve::{EvolveBakeConfig, PendingEvolveBlock};

impl Timeline {
    /// Register an `evolve` block during the statement walk, seeding `Pending`
    /// variable tracks for its `pub state` exports without mutating `self.env.overrides`.
    pub(super) fn process_evolve_stmt(
        &mut self,
        modifiers: &[Modifier],
        body: &[Stmt],
        span: Option<Span>,
        time_ms: f64,
        parent_label: Option<&str>,
    ) {
        let mut specialized_modifiers = modifiers.to_vec();
        let mut specialized_body = body.to_vec();

        if let Some((source_prefix, concrete_prefix)) =
            parent_label.and_then(indexed_component::alias)
        {
            let source_state_prefix = format!("{}__", source_prefix.replace('.', "__"));
            let concrete_state_prefix = format!("{}__", concrete_prefix.replace('.', "__"));
            let mut local_renames: HashMap<String, String> = HashMap::new();
            for stmt in &specialized_body {
                if let Stmt::StateDecl {
                    is_pub: true, name, ..
                } = stmt
                    && let Some(suffix) = name.strip_prefix(&source_state_prefix)
                    && !name.starts_with(&concrete_state_prefix)
                {
                    let concrete_name = format!("{concrete_state_prefix}{suffix}");
                    local_renames.insert(name.clone(), concrete_name);
                }
            }
            if !local_renames.is_empty() {
                self.deferred_build.evolve_state_aliases.extend(local_renames);
            }
            specialized_modifiers = indexed_component::specialize_modifier_paths(
                &specialized_modifiers,
                &source_prefix,
                &concrete_prefix,
            );
        }

        if !self.deferred_build.evolve_state_aliases.is_empty() {
            specialized_modifiers = indexed_component::specialize_evolve_state_refs_modifiers(
                specialized_modifiers,
                &self.deferred_build.evolve_state_aliases,
            );
            specialized_body = indexed_component::specialize_evolve_state_refs_stmts(
                specialized_body,
                &self.deferred_build.evolve_state_aliases,
            );
        }

        let at_ms = time_ms.round().max(0.0) as u64;
        let at_eval_env = self.build_eval_env(at_ms);
        let from_ms = specialized_modifiers
            .iter()
            .find(|m| m.name.as_deref() == Some("from"))
            .and_then(|m| crate::timeline::utils::evaluate_expr(&m.value, &at_eval_env).ok())
            .and_then(|val| match val {
                Value::Duration(s) | Value::Num(s) if s.is_finite() && s >= 0.0 => {
                    Some((s * 1000.0).round() as u64)
                },
                _ => None,
            })
            .unwrap_or(at_ms);

        let dt_s = specialized_modifiers
            .iter()
            .find(|m| m.name.as_deref() == Some("dt"))
            .and_then(|m| crate::timeline::utils::evaluate_expr(&m.value, &at_eval_env).ok())
            .and_then(|val| match val {
                Value::Duration(s) | Value::Num(s) if s.is_finite() && s > 0.0 => Some(s),
                _ => None,
            })
            .unwrap_or_else(|| EvolveBakeConfig::for_quality(self.build_quality).default_dt_s);

        let mut init_env = self.build_eval_env(from_ms);
        init_env.set("t", Value::Num(from_ms as f64 / 1000.0));
        init_env.set("elapsed", Value::Num(0.0));
        init_env.set("dt", Value::Num(dt_s));

        let mut pub_state_names = Vec::new();
        for stmt in &specialized_body {
            match stmt {
                Stmt::Comment(..) => continue,
                Stmt::StateDecl {
                    is_pub,
                    name,
                    value,
                    ..
                } => {
                    if let Ok(initial_val) = evaluate_expr(value, &init_env) {
                        init_env.set(name, initial_val.clone());
                        if *is_pub {
                            std::sync::Arc::make_mut(&mut self.variable_tracks).insert(
                                name.clone(),
                                crate::timeline::VariableTrack::from_pending_evolve(
                                    from_ms,
                                    initial_val.clone(),
                                ),
                            );
                            self.env.insert_pending_baked_signal(
                                name.clone(),
                                crate::timeline::evolve::BakedTrackState::Pending {
                                    from_ms,
                                    initial: initial_val,
                                },
                            );
                            self.variable_tracks_monotonic_ms = None;
                            pub_state_names.push(name.clone());
                        }
                    } else if *is_pub {
                        pub_state_names.push(name.clone());
                    }
                },
                _ => break,
            }
        }

        self.deferred_build.pending_evolve_blocks.push(PendingEvolveBlock {
            modifiers: specialized_modifiers,
            body: specialized_body,
            span,
            at_ms,
            initial_env: self.env.clone(),
            pub_state_names,
        });
    }
}
