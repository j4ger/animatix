//! Pre-scan of the expanded AST for actor labels referenced by expressions.
//!
//! Without a pre-scan, a build-time evaluation environment would inject every
//! property of every declared track on every [`Timeline::build_eval_env`] call,
//! making environment construction O(declarations²). Expressions, however, can
//! only reference an actor label that appears textually in the program: member
//! access like `pulse.size.x` forms a static chain of field expressions.
//!
//! Collecting those roots once per build lets the build environment inject
//! only referenced actors' properties:
//! - Over-injection (collecting too much) stays perfectly safe — those keys are simply unused.
//! - Under-injection fails loudly as an undefined-variable error instead of silently producing
//!   wrong values.
//!
//! The walk must stay exhaustive over [`Stmt`] and [`Expr`] variants (no
//! catch-all arm) so newly added syntax cannot silently escape collection.

use std::collections::{HashMap, HashSet};

use animatix_syntax::ast::{Expr, InlineItem, Property, Stmt, TargetSegment};

/// Pre-scan results of the expanded AST for property and state queries.
#[derive(Clone, Debug, Default)]
pub(crate) struct ReferenceScan {
    /// Actor labels referenced anywhere in the AST (statements, actions, expressions).
    pub roots: HashSet<String>,
    /// Whether `scene.stats.*` was referenced.
    pub stats_used: bool,
    /// Whether `is_animating` or a property reference (`&actor.prop`) was used.
    pub is_animating_used: bool,
    /// Actor labels that appeared as bare identifiers in expressions without a dot accessor.
    pub wildcard_actors: HashSet<String>,
    /// Map from actor label to the specific property names referenced in expressions.
    pub referenced_properties: HashMap<String, HashSet<String>>,
}

/// Normalize an identifier to its actor-label root: the first dotted segment
/// of `pulse.size.x` is the label `pulse`.
#[inline]
fn normalize_root(name: &str) -> String {
    match name.split_once('.') {
        Some((root, _)) => root.to_string(),
        None => name.to_string(),
    }
}

/// Actor labels can themselves be dotted (component descendants). Retain
/// each possible actor/property split; only existing entities consume a slot
/// when the injection plan is built.
fn collect_path_references<'a>(parts: impl Iterator<Item = &'a str>, scan: &mut ReferenceScan) {
    let parts: Vec<_> = parts.collect();
    let mut actor = String::new();
    for pair in parts.windows(2) {
        if !actor.is_empty() {
            actor.push('.');
        }
        actor.push_str(pair[0]);
        let prop = pair[1];
        scan.roots.insert(actor.clone());
        let entry = scan.referenced_properties.entry(actor.clone()).or_default();
        entry.insert(prop.to_string());
        match prop {
            "x" | "y" => {
                entry.insert("at".to_string());
            },
            "radius" => {
                entry.insert("size".to_string());
            },
            "r" | "g" | "b" | "a" => {
                entry.insert("color".to_string());
            },
            _ => {}, // Other properties need no aggregate parent injection.
        }
    }
}

fn collect_expr_roots(expr: &Expr, scan: &mut ReferenceScan) {
    match expr {
        Expr::Num(_)
        | Expr::Duration(_)
        | Expr::Unit
        | Expr::QualifiedPath(_)
        | Expr::Percent(_)
        | Expr::Str(_)
        | Expr::Color(_)
        | Expr::Bool(_)
        | Expr::Null => {},
        Expr::Ident(name) => {
            if name.starts_with("scene.stats") {
                scan.stats_used = true;
            }
            if name.contains('.') {
                collect_path_references(name.split('.'), scan);
            } else {
                scan.roots.insert(name.clone());
                scan.wildcard_actors.insert(name.clone());
            }
        },
        Expr::Path(parts) => {
            if parts.len() >= 2 && parts[0] == "scene" && parts[1] == "stats" {
                scan.stats_used = true;
            }
            if parts.len() >= 2 {
                collect_path_references(parts.iter().flat_map(|part| part.split('.')), scan);
            } else if let Some(first) = parts.first() {
                let root = normalize_root(first);
                scan.roots.insert(root.clone());
                scan.wildcard_actors.insert(root);
            }
        },
        Expr::Index(container, index) => {
            collect_expr_roots(container, scan);
            collect_expr_roots(index, scan);
        },
        Expr::Tuple(items) | Expr::List(items) => {
            for item in items {
                collect_expr_roots(item, scan);
            }
        },
        Expr::Binary(a, _, b) => {
            collect_expr_roots(a, scan);
            collect_expr_roots(b, scan);
        },
        Expr::Unary(op, e) => {
            if *op == animatix_syntax::ast::UnaryOp::Ref {
                scan.is_animating_used = true;
            }
            collect_expr_roots(e, scan);
        },
        // The function name resolves against the stdlib / user fns in the base
        // environment, not against actor tracks; arguments may reference actors.
        Expr::Call(callee, args) => {
            if callee
                .callable_name()
                .is_some_and(|name| name == "is_animating" || name == "std::is_animating")
            {
                scan.is_animating_used = true;
            }
            // A field callee can read an actor receiver; an identifier callee
            // resolves in the callable namespace, never as an actor property.
            if matches!(callee.as_ref(), Expr::Field(..) | Expr::Index(..)) {
                collect_expr_roots(callee, scan);
            }
            for arg in args {
                collect_expr_roots(&arg.value, scan);
            }
        },
        Expr::Field(receiver, field) => {
            collect_expr_roots(receiver, scan);
            if let Some(root) = receiver.callable_name() {
                let path = format!("{root}.{field}");
                if path == "scene.stats" || path.starts_with("scene.stats.") {
                    scan.stats_used = true;
                }
                collect_path_references(path.split('.'), scan);
            }
        },
        Expr::Timeline(plan) | Expr::Sequence(plan) => collect_stmt_roots(&plan.statements, scan),
        Expr::Stagger { modifiers, plan } => {
            for modifier in modifiers {
                collect_expr_roots(&modifier.value, scan);
            }
            collect_stmt_roots(&plan.statements, scan);
        },
        Expr::Closure(_, body) => collect_expr_roots(body, scan),
        Expr::LetChain(bindings, tail) => {
            for (_, value) in bindings {
                collect_expr_roots(value, scan);
            }
            collect_expr_roots(tail, scan);
        },
        Expr::Conditional(condition, then_expr, else_expr) => {
            collect_expr_roots(condition, scan);
            collect_expr_roots(then_expr, scan);
            collect_expr_roots(else_expr, scan);
        },
        Expr::Match(scrutinee, arms) => {
            collect_expr_roots(scrutinee, scan);
            for (_, body) in arms {
                collect_expr_roots(body, scan);
            }
        },
        Expr::Construct(_, props) => collect_property_roots(props, scan),
    }
}

fn collect_property_roots(props: &[Property], scan: &mut ReferenceScan) {
    for prop in props {
        collect_expr_roots(&prop.value, scan);
    }
}

fn collect_target_roots(target: &[TargetSegment], scan: &mut ReferenceScan) {
    for segment in target {
        match segment {
            TargetSegment::Static(name) => {
                scan.roots.insert(normalize_root(name));
            },
            TargetSegment::Indexed { base, index } => {
                scan.roots.insert(normalize_root(base));
                collect_expr_roots(index, scan);
            },
            TargetSegment::Wildcard { base } => {
                scan.roots.insert(normalize_root(base));
            },
            TargetSegment::Slice { base, start, end } => {
                scan.roots.insert(normalize_root(base));
                collect_expr_roots(start, scan);
                collect_expr_roots(end, scan);
            },
        }
    }
}

fn collect_inline_item_roots(items: &[InlineItem], scan: &mut ReferenceScan) {
    for item in items {
        match item {
            InlineItem::Anonymous {
                positional_args,
                props,
                modifiers,
                children,
                ..
            } => {
                for arg in positional_args {
                    collect_expr_roots(&arg.value, scan);
                }
                collect_property_roots(props, scan);
                for modifier in modifiers {
                    collect_expr_roots(&modifier.value, scan);
                }
                collect_inline_item_roots(children, scan);
            },
            InlineItem::Labeled {
                array_index,
                positional_args,
                props,
                modifiers,
                children,
                ..
            } => {
                if let Some(index) = array_index {
                    collect_expr_roots(index, scan);
                }
                for arg in positional_args {
                    collect_expr_roots(&arg.value, scan);
                }
                collect_property_roots(props, scan);
                for modifier in modifiers {
                    collect_expr_roots(&modifier.value, scan);
                }
                collect_inline_item_roots(children, scan);
            },
            InlineItem::ForLoop { iterable, body, .. } => {
                collect_expr_roots(iterable, scan);
                collect_inline_item_roots(body, scan);
            },
            // A slot marker references no actors; fills carry the slotted items.
            InlineItem::Expr(expr, _) => collect_expr_roots(expr, scan),
            InlineItem::ComponentBody(body) => collect_stmt_roots(body, scan),
            InlineItem::SlotMarker => {},
            InlineItem::SlotFill { items, .. } => {
                collect_inline_item_roots(items, scan);
            },
        }
    }
}

fn collect_stmt_roots(stmts: &[Stmt], scan: &mut ReferenceScan) {
    for stmt in stmts {
        match stmt {
            Stmt::LetDecl { value, .. } => collect_expr_roots(value, scan),
            Stmt::ActorDecl {
                array_index,
                positional_args,
                props,
                modifiers,
                children,
                ..
            } => {
                if let Some(index) = array_index {
                    collect_expr_roots(index, scan);
                }
                for arg in positional_args {
                    collect_expr_roots(&arg.value, scan);
                }
                collect_property_roots(props, scan);
                for modifier in modifiers {
                    collect_expr_roots(&modifier.value, scan);
                }
                collect_inline_item_roots(children, scan);
            },
            // Type aliases, imports, and comments carry no expressions that
            // resolve against actor tracks.
            Stmt::TypeAlias { .. }
            | Stmt::PublicProp { .. }
            | Stmt::Import { .. }
            | Stmt::Comment(..) => {},
            Stmt::Keyframe {
                time,
                modifiers,
                body,
                ..
            }
            | Stmt::RelativeKeyframe {
                offset: time,
                modifiers,
                body,
                ..
            } => {
                if let animatix_syntax::ast::Time::Expression(expr) = time {
                    collect_expr_roots(expr, scan);
                }
                for modifier in modifiers {
                    collect_expr_roots(&modifier.value, scan);
                }
                collect_stmt_roots(body, scan);
            },
            Stmt::RelativeEndKeyframe {
                offset,
                modifiers,
                body,
                ..
            } => {
                if let Some(animatix_syntax::ast::Time::Expression(expr)) = offset {
                    collect_expr_roots(expr, scan);
                }
                for modifier in modifiers {
                    collect_expr_roots(&modifier.value, scan);
                }
                collect_stmt_roots(body, scan);
            },
            Stmt::Assignment {
                target,
                property,
                value,
                modifiers,
                ..
            } => {
                collect_target_roots(target, scan);
                if target.is_empty() && !property.is_empty() {
                    scan.roots.insert(normalize_root(property));
                }
                collect_expr_roots(value, scan);
                for modifier in modifiers {
                    collect_expr_roots(&modifier.value, scan);
                }
            },
            Stmt::Sequence { body, .. } | Stmt::Always { body, .. } => {
                collect_stmt_roots(body, scan);
            },
            Stmt::Stagger {
                modifiers, body, ..
            } => {
                for modifier in modifiers {
                    collect_expr_roots(&modifier.value, scan);
                }
                collect_stmt_roots(body, scan);
            },
            Stmt::ReactiveBinding {
                target,
                property: _,
                value,
                value_span: _,
                span: _,
            } => {
                collect_target_roots(target, scan);
                collect_expr_roots(value, scan);
            },
            Stmt::Conditional {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                collect_expr_roots(condition, scan);
                collect_stmt_roots(then_branch, scan);
                if let Some(else_branch) = else_branch {
                    collect_stmt_roots(else_branch, scan);
                }
            },
            Stmt::Match {
                scrutinee, arms, ..
            } => {
                collect_expr_roots(scrutinee, scan);
                for (_, body) in arms {
                    collect_stmt_roots(body, scan);
                }
            },
            Stmt::ForLoop {
                iterable,
                body,
                modifiers,
                ..
            } => {
                collect_expr_roots(iterable, scan);
                for modifier in modifiers {
                    collect_expr_roots(&modifier.value, scan);
                }
                collect_stmt_roots(body, scan);
            },
            Stmt::ComponentDef(def, _) => collect_stmt_roots(&def.body, scan),
            Stmt::FnDecl { body, .. } => collect_stmt_roots(body, scan),
            Stmt::Block { body, .. } => collect_stmt_roots(body, scan),
            Stmt::Return { value, .. } => {
                if let Some(value) = value {
                    collect_expr_roots(value, scan);
                }
            },
            Stmt::Expr {
                expr, modifiers, ..
            } => {
                collect_expr_roots(expr, scan);
                for modifier in modifiers {
                    collect_expr_roots(&modifier.value, scan);
                }
            },
            Stmt::Config { settings, .. } => collect_property_roots(settings, scan),
            Stmt::Scene { config, body, .. } => {
                collect_property_roots(config, scan);
                collect_stmt_roots(body, scan);
            },
            // Play transitions and step pause markers carry no actor tracks.
            Stmt::Play { .. } | Stmt::Step { .. } => {},
        }
    }
}

/// Collect every actor label root referenced by any expression in `stmts`,
/// whether `scene.stats.*` was referenced, whether `is_animating` was used,
/// and selective per-actor property access mappings.
pub(crate) fn scan_references(stmts: &[Stmt]) -> ReferenceScan {
    let mut scan = ReferenceScan::default();
    collect_stmt_roots(stmts, &mut scan);
    scan
}

pub(super) fn scan_inline_references(items: &[InlineItem]) -> ReferenceScan {
    let mut scan = ReferenceScan::default();
    collect_inline_item_roots(items, &mut scan);
    scan
}

impl crate::timeline::Timeline {
    pub(crate) fn merge_reference_scan(&mut self, scan: ReferenceScan) {
        if let Some(roots) = self.referenced_roots.as_mut() {
            let old_len = roots.len();
            roots.extend(scan.roots);
            if roots.len() != old_len
                && let Some(index) = self.eval_caches.build_lookup_index.get_mut()
            {
                *index = Default::default();
            }
        }
        self.stats_used |= scan.stats_used;
        self.is_animating_used |= scan.is_animating_used;
        self.wildcard_actors.extend(scan.wildcard_actors);
        for (label, properties) in scan.referenced_properties {
            self.referenced_properties.entry(label).or_default().extend(properties);
        }
    }
}

/// Collect every actor label root referenced by any expression in `stmts`.
#[cfg(test)]
pub(crate) fn collect_referenced_roots(stmts: &[Stmt]) -> HashSet<String> {
    scan_references(stmts).roots
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roots_of(source: &str) -> HashSet<String> {
        let (stmts, _) = animatix_syntax::parser::parse_source(source);
        collect_referenced_roots(&stmts.expect("test fixture should parse"))
    }

    #[test]
    fn cross_actor_references_are_collected() {
        let roots = roots_of(
            r#"
#0s
pulse: Rect, size: (120, 120), at: (280, 390)
echo: Ellipse, size: (40, 40), at: pulse.at

always {
  echo.size = (pulse.size.x / 3, pulse.size.y / 3)
}
"#,
        );
        assert!(roots.contains("pulse"), "referenced actor must be collected");
        assert!(roots.contains("echo"), "assignment target must be collected");
    }

    #[test]
    fn unreferenced_actors_are_not_collected() {
        let roots = roots_of(
            r#"
#0s
a: Rect, size: (100, 100), at: (200, 200)
b: Ellipse, size: (50, 50), at: (600, 300)
"#,
        );
        // Declarations themselves do not make an actor referenced; only
        // expressions naming them do.
        assert!(!roots.contains("a"), "literal-only declarations add no roots");
        assert!(!roots.contains("b"));
    }

    #[test]
    fn action_targets_and_closures_are_collected() {
        let roots = roots_of(
            r#"
#0s
btn: Rect, size: (80, 80)
plot1: Plot, func: (x) => sin(x * gain)

#1s
move(btn, to: (400, 300), duration: 500ms)
"#,
        );
        assert!(roots.contains("btn"), "action targets are actor references");
        // Closure bodies are walked; `gain` may or may not be an actor but
        // collecting it is the safe direction.
        assert!(roots.contains("gain"));
    }

    #[test]
    fn selective_property_scan_tracks_properties_and_animating_state() {
        let (stmts, _) = animatix_syntax::parser::parse_source(
            r#"
#0s
pulse: Rect, size: (120, 120), at: (280, 390)
echo: Ellipse, size: (40, 40), at: pulse.at

always {
  echo.size = (pulse.size.x / 3, pulse.size.y / 3)
}
"#,
        );
        let scan = scan_references(&stmts.unwrap());
        assert!(!scan.is_animating_used);
        let pulse_props = scan.referenced_properties.get("pulse").unwrap();
        assert!(pulse_props.contains("size"));
        assert!(pulse_props.contains("at"));
        // Never referenced properties should not be present
        assert!(!pulse_props.contains("color"));
        assert!(!pulse_props.contains("opacity"));
        // echo is only an assignment target, not read in expressions
        assert!(!scan.referenced_properties.contains_key("echo"));
    }

    #[test]
    fn is_animating_and_ref_are_detected() {
        let (stmts, _) = animatix_syntax::parser::parse_source(
            r#"
#0s
box: Rect, size: (80, 40), at: (100, 100)
always {
  let moving = is_animating(&box.at)
}
"#,
        );
        let scan = scan_references(&stmts.unwrap());
        assert!(scan.is_animating_used);
        let box_props = scan.referenced_properties.get("box").unwrap();
        assert!(box_props.contains("at"));
    }
}

#[cfg(test)]
mod direct_read_tests {
    use super::*;

    #[test]
    fn full_scene_lookup_preserves_direct_receivers_for_opaque_consumers() {
        let (ast, errors) = animatix_syntax::parser::parse_source(
            "let value = sample.rotation\nlet handle = other\nlet call = method_target.rotation()",
        );
        assert!(errors.is_empty());
        let scan = scan_references(&ast.unwrap());
        assert!(scan.referenced_properties["sample"].contains("rotation"));
        assert!(scan.wildcard_actors.contains("sample"));
        assert!(scan.wildcard_actors.contains("other"));
        assert!(scan.wildcard_actors.contains("method_target"));
    }
}

#[cfg(test)]
mod lookup_visibility_tests {
    use crate::extension_context::{
        CallableDescriptor, CallablePhase, CallableType, ExtensionContext,
    };
    use crate::timeline::{Timeline, Value};

    #[test]
    fn misspelled_receiver_suggests_a_property_not_explicitly_read() {
        let (ast, errors) = animatix_syntax::parser::parse_source(
            "#0s\ngauge: Rect, rotation: 0.75\nseen: Rect, opacity: gauge.opacity\nout: Rect, stroke_width: guage.rotation",
        );
        assert!(errors.is_empty());
        let report = Timeline::build_with_diagnostics(&ast.unwrap(), &Default::default());
        assert!(
            report
                .diagnostics
                .iter()
                .any(|d| d.message.contains("Did you mean 'gauge.rotation'?"))
        );
    }

    #[test]
    fn registered_callable_can_read_other_properties_of_a_referenced_actor() {
        let (ast, errors) = animatix_syntax::parser::parse_source(
            "#0s\ngauge: Rect, rotation: 0.75\nseen: Rect, opacity: gauge.opacity\nout: Rect, rotation: test::angle()",
        );
        assert!(errors.is_empty());
        let mut ctx = ExtensionContext::new();
        ctx.register_callable(
            CallableDescriptor {
                namespace: "test".into(),
                name: "angle".into(),
                params: vec![],
                return_type: CallableType::Num,
                phase: CallablePhase::Build,
                help: "Read the gauge rotation".into(),
                category: "Test".into(),
            },
            |_, env| Ok(env.get("gauge.rotation").unwrap_or(Value::Num(-1.0))),
        )
        .unwrap();
        let report = Timeline::build_with_context(&ast.unwrap(), &Default::default(), ctx.into());
        assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
        let id = report.output.get_entity_id("out").unwrap();
        let field = crate::timeline::property_registry::lookup_property("rotation").unwrap();
        assert_eq!(
            report.output.world().read_property_value_or_default(id, field, 0),
            crate::timeline::PropertyValue::F32(0.75),
        );
    }

    #[test]
    fn host_merge_and_stdlib_reload_preserve_build_binding_precedence() {
        use crate::timeline::{Environment, env::EnvMap, load_standard_library};
        let (ast, errors) = animatix_syntax::parser::parse_source(
            "#0s\nsample: Rect, rotation: test::scope()\ngauge: Rect\nsin: Rect",
        );
        assert!(errors.is_empty());
        let mut ctx = ExtensionContext::new();
        ctx.register_callable(
            CallableDescriptor {
                namespace: "test".into(),
                name: "scope".into(),
                params: vec![],
                return_type: CallableType::Num,
                phase: CallablePhase::Build,
                category: "Test".into(),
                help: "Check the public environment of a host callback".into(),
            },
            |_, env| {
                let mut base = EnvMap::default();
                base.insert("gauge".into(), Value::Num(-1.0));
                let mut merged = env.clone();
                merged.extend_from(&Environment::with_base(base.into()));
                assert!(matches!(merged.get("gauge"), Some(Value::ActorRef(_))));

                let mut reloaded = env.clone();
                assert!(matches!(reloaded.get("sin"), Some(Value::ActorRef(_))));
                load_standard_library(&mut reloaded);
                assert!(matches!(reloaded.get("sin"), Some(Value::NativeFn(_))));
                Ok(Value::Num(0.75))
            },
        )
        .unwrap();
        let report = Timeline::build_with_context(&ast.unwrap(), &Default::default(), ctx.into());
        assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
        let id = report.output.get_entity_id("sample").unwrap();
        let field = crate::timeline::property_registry::lookup_property("rotation").unwrap();
        assert_eq!(
            report.output.world().read_property_value_or_default(id, field, 0),
            crate::timeline::PropertyValue::F32(0.75)
        );
    }
}
