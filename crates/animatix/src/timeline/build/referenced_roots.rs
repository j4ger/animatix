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

use std::collections::{HashMap, HashSet, VecDeque};

use animatix_core::callable::{CallablePhase, CallableType};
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
    /// Actor labels that may require full property injection at frame time.
    pub frame_wildcard_actors: HashSet<String>,
    /// Whether a frame expression invokes an opaque (non-stdlib, non-local) callable.
    pub has_opaque_frame_calls: bool,
    /// Map from actor label to the specific property names referenced in expressions.
    pub referenced_properties: HashMap<String, HashSet<String>>,
}

#[derive(Clone, Copy)]
struct WalkMode {
    in_frame_expr: bool,
    can_alias_actor: bool,
    suppress_frame_wildcard: bool,
}

impl WalkMode {
    const BUILD: Self = Self {
        in_frame_expr: false,
        can_alias_actor: false,
        suppress_frame_wildcard: false,
    };

    const ALIAS: Self = Self {
        in_frame_expr: false,
        can_alias_actor: true,
        suppress_frame_wildcard: false,
    };

    const FRAME: Self = Self {
        in_frame_expr: true,
        can_alias_actor: true,
        suppress_frame_wildcard: false,
    };

    fn without_alias(self) -> Self {
        Self {
            can_alias_actor: false,
            ..self
        }
    }

    fn suppress_frame_wildcard(self) -> Self {
        Self {
            can_alias_actor: false,
            suppress_frame_wildcard: true,
            ..self
        }
    }
}

#[derive(Clone, Default)]
struct FnFrameEffect {
    frame_wildcards: HashSet<String>,
    calls_opaque: bool,
    callees: HashSet<String>,
}

#[derive(Default)]
struct ScanState {
    scan: ReferenceScan,
    declared_fns: HashSet<String>,
    fn_effects: HashMap<String, FnFrameEffect>,
    method_effects: Vec<FnFrameEffect>,
    current_fn: Option<FnFrameEffect>,
    in_component_def: bool,
    frame_called_fns: HashSet<String>,
    frame_method_called: bool,
}

impl ScanState {
    fn record_frame_wildcard(&mut self, name: &str, mode: WalkMode) {
        if mode.suppress_frame_wildcard || (!mode.in_frame_expr && !mode.can_alias_actor) {
            return;
        }
        if let Some(effect) = &mut self.current_fn
            && !mode.in_frame_expr
        {
            // Non-frame statements inside a user `fn` only affect frame env if the fn
            // is actually reachable from a frame expression or plot function.
            if mode.can_alias_actor {
                effect.frame_wildcards.insert(name.to_string());
            }
            return;
        }
        if let Some(effect) = &mut self.current_fn {
            effect.frame_wildcards.insert(name.to_string());
        } else {
            self.scan.frame_wildcard_actors.insert(name.to_string());
        }
    }

    fn record_frame_call(&mut self, callee_name: &str, mode: WalkMode) {
        if is_known_standard_callable(callee_name) {
            return;
        }
        if mode.in_frame_expr {
            if let Some(effect) = &mut self.current_fn {
                effect.callees.insert(callee_name.to_string());
            } else {
                self.frame_called_fns.insert(callee_name.to_string());
            }
        } else if let Some(effect) = &mut self.current_fn {
            effect.callees.insert(callee_name.to_string());
        }
    }

    fn record_opaque_frame_call(&mut self, mode: WalkMode) {
        if !mode.in_frame_expr {
            return;
        }
        if let Some(effect) = &mut self.current_fn {
            effect.calls_opaque = true;
        } else {
            self.scan.has_opaque_frame_calls = true;
        }
    }

    fn finish(mut self) -> ReferenceScan {
        let mut visited = HashSet::new();
        let mut queue: VecDeque<String> = self.frame_called_fns.drain().collect();
        while let Some(name) = queue.pop_front() {
            if !visited.insert(name.clone()) {
                continue;
            }
            if !self.declared_fns.contains(&name) {
                self.scan.has_opaque_frame_calls = true;
                continue;
            }
            if let Some(effect) = self.fn_effects.get(&name) {
                self.scan.frame_wildcard_actors.extend(effect.frame_wildcards.iter().cloned());
                self.scan.has_opaque_frame_calls |= effect.calls_opaque;
                for callee in &effect.callees {
                    if !visited.contains(callee) {
                        queue.push_back(callee.clone());
                    }
                }
            }
        }
        if self.frame_method_called {
            for effect in &self.method_effects {
                self.scan.frame_wildcard_actors.extend(effect.frame_wildcards.iter().cloned());
                self.scan.has_opaque_frame_calls |= effect.calls_opaque;
                let mut method_queue: VecDeque<String> = effect.callees.iter().cloned().collect();
                while let Some(callee) = method_queue.pop_front() {
                    if !visited.insert(callee.clone()) {
                        continue;
                    }
                    if !self.declared_fns.contains(&callee) {
                        self.scan.has_opaque_frame_calls = true;
                        continue;
                    }
                    if let Some(fn_eff) = self.fn_effects.get(&callee) {
                        self.scan
                            .frame_wildcard_actors
                            .extend(fn_eff.frame_wildcards.iter().cloned());
                        self.scan.has_opaque_frame_calls |= fn_eff.calls_opaque;
                        for next in &fn_eff.callees {
                            method_queue.push_back(next.clone());
                        }
                    }
                }
            }
        }
        self.scan
    }
}

fn is_known_standard_callable(name: &str) -> bool {
    crate::timeline::builtins::is_standard_callable_name(name)
        || animatix_core::builtins::callable::callable(name).is_some()
}

fn is_timeline_build_action(name: &str) -> bool {
    animatix_core::builtins::callable::callable(name).is_some_and(|descriptor| {
        descriptor.phase == CallablePhase::Build && descriptor.return_type == CallableType::Timeline
    })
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
            "z" => {
                entry.insert("xyz".to_string());
            },
            "radius" | "radius_x" | "radius_y" => {
                entry.insert("size".to_string());
            },
            "r" | "g" | "b" | "a" => {
                entry.insert("color".to_string());
            },
            "top_left" | "top" | "top_right" | "left" | "center" | "right" | "bottom_left"
            | "bottom" | "bottom_right" => {
                entry.insert("at".to_string());
                entry.insert("size".to_string());
            },
            _ => {}, // Other properties need no aggregate parent injection.
        }
    }
}

fn collect_expr_roots(expr: &Expr, state: &mut ScanState, mode: WalkMode) {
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
                state.scan.stats_used = true;
            }
            if name.contains('.') {
                collect_path_references(name.split('.'), &mut state.scan);
            } else {
                state.scan.roots.insert(name.clone());
                state.scan.wildcard_actors.insert(name.clone());
                state.record_frame_wildcard(name, mode);
            }
        },
        Expr::Path(parts) => {
            if parts.len() >= 2 && parts[0] == "scene" && parts[1] == "stats" {
                state.scan.stats_used = true;
            }
            if parts.len() >= 2 {
                collect_path_references(
                    parts.iter().flat_map(|part| part.split('.')),
                    &mut state.scan,
                );
            } else if let Some(first) = parts.first() {
                let root = normalize_root(first);
                state.scan.roots.insert(root.clone());
                state.scan.wildcard_actors.insert(root.clone());
                state.record_frame_wildcard(&root, mode);
            }
        },
        Expr::Index(container, index) => {
            collect_expr_roots(container, state, mode);
            collect_expr_roots(index, state, mode.without_alias());
        },
        Expr::Tuple(items) | Expr::List(items) => {
            for item in items {
                collect_expr_roots(item, state, mode);
            }
        },
        Expr::Binary(a, _, b) => {
            let arg_mode = mode.without_alias();
            collect_expr_roots(a, state, arg_mode);
            collect_expr_roots(b, state, arg_mode);
        },
        Expr::Unary(op, e) => {
            if *op == animatix_syntax::ast::UnaryOp::Ref {
                state.scan.is_animating_used = true;
            }
            collect_expr_roots(e, state, mode.without_alias());
        },
        // The function name resolves against the stdlib / user fns in the base
        // environment, not against actor tracks; arguments may reference actors.
        Expr::Call(callee, args) => collect_call_roots(callee, args, state, mode),
        Expr::Field(receiver, field) => {
            let receiver_mode = if receiver.callable_name().is_some() {
                mode.suppress_frame_wildcard()
            } else {
                mode
            };
            collect_expr_roots(receiver, state, receiver_mode);
            if let Some(root) = receiver.callable_name() {
                let path = format!("{root}.{field}");
                if path == "scene.stats" || path.starts_with("scene.stats.") {
                    state.scan.stats_used = true;
                }
                collect_path_references(path.split('.'), &mut state.scan);
            }
        },
        Expr::Timeline(plan) | Expr::Sequence(plan) => {
            collect_stmt_roots(&plan.statements, state, WalkMode::BUILD)
        },
        Expr::Stagger { modifiers, plan } => {
            for modifier in modifiers {
                collect_expr_roots(&modifier.value, state, WalkMode::BUILD);
            }
            collect_stmt_roots(&plan.statements, state, WalkMode::BUILD);
        },
        Expr::Closure(_, body) => collect_expr_roots(body, state, WalkMode::FRAME),
        Expr::LetChain(bindings, tail) => {
            for (_, value) in bindings {
                let binding_mode = WalkMode {
                    in_frame_expr: mode.in_frame_expr,
                    can_alias_actor: true,
                    suppress_frame_wildcard: false,
                };
                collect_expr_roots(value, state, binding_mode);
            }
            collect_expr_roots(tail, state, mode);
        },
        Expr::Conditional(condition, then_expr, else_expr) => {
            collect_expr_roots(condition, state, mode.without_alias());
            collect_expr_roots(then_expr, state, mode);
            collect_expr_roots(else_expr, state, mode);
        },
        Expr::Match(scrutinee, arms) => {
            collect_expr_roots(scrutinee, state, mode.without_alias());
            for (_, body) in arms {
                collect_expr_roots(body, state, mode);
            }
        },
        Expr::Construct(_, props) => collect_property_roots(props, state, mode),
    }
}

fn collect_call_roots(
    callee: &Expr,
    args: &[animatix_syntax::ast::CallArgument],
    state: &mut ScanState,
    mode: WalkMode,
) {
    let callee_name = callee.callable_name();
    if callee_name
        .as_deref()
        .is_some_and(|name| name == "is_animating" || name == "std::is_animating")
    {
        state.scan.is_animating_used = true;
    }
    if let Expr::Field(receiver, field) = callee {
        let receiver_mode = WalkMode {
            in_frame_expr: mode.in_frame_expr,
            can_alias_actor: true,
            suppress_frame_wildcard: false,
        };
        collect_expr_roots(receiver, state, receiver_mode);
        if let Some(root) = receiver.callable_name() {
            let path = format!("{root}.{field}");
            if path == "scene.stats" || path.starts_with("scene.stats.") {
                state.scan.stats_used = true;
            }
            collect_path_references(path.split('.'), &mut state.scan);
            // Keep only the top-level root (matching `wildcard_actors`), never dotted descendants
            // like `slow.graph` whose `.at` would otherwise be injected twice into `graph.map`.
            let top_root = root.split('.').next().unwrap_or(&root);
            state.record_frame_wildcard(top_root, receiver_mode);
        }
        if mode.in_frame_expr || state.current_fn.is_some() {
            state.frame_method_called = true;
        }
    } else if matches!(callee, Expr::Index(..)) {
        // Indexed method calls resolve dynamically; preserve frame wildcard tracking.
        let receiver_mode = WalkMode {
            in_frame_expr: mode.in_frame_expr,
            can_alias_actor: true,
            suppress_frame_wildcard: false,
        };
        collect_expr_roots(callee, state, receiver_mode);
        if mode.in_frame_expr || state.current_fn.is_some() {
            state.frame_method_called = true;
        }
    } else if let Some(name) = callee_name.as_deref() {
        state.record_frame_call(name, mode);
    } else {
        state.record_opaque_frame_call(mode);
    }
    let is_build_action = callee_name.as_deref().is_some_and(is_timeline_build_action);
    let arg_mode = if is_build_action {
        WalkMode::BUILD
    } else {
        WalkMode {
            in_frame_expr: mode.in_frame_expr,
            can_alias_actor: mode.in_frame_expr || mode.can_alias_actor,
            suppress_frame_wildcard: false,
        }
    };
    for arg in args {
        // A bare identifier passed directly to a built-in timeline action is a
        // target actor (or a scalar parameter), never a property read. Keep the
        // root so build-environment diagnostics still see the label, but do not
        // mark it wildcard: that would inject every property of every action
        // target on each `build_eval_env` call.
        if is_build_action
            && let Expr::Ident(name) = &arg.value
            && !name.contains('.')
        {
            state.scan.roots.insert(name.clone());
            continue;
        }
        collect_expr_roots(&arg.value, state, arg_mode);
    }
}

fn collect_property_roots(props: &[Property], state: &mut ScanState, mode: WalkMode) {
    for prop in props {
        if matches!(prop.name.as_str(), "func" | "curve" | "field" | "surface")
            && let Expr::Ident(fn_name) = &prop.value
            && !is_known_standard_callable(fn_name)
        {
            state.frame_called_fns.insert(fn_name.clone());
        }
        collect_expr_roots(&prop.value, state, mode);
    }
}

fn collect_target_roots(target: &[TargetSegment], state: &mut ScanState) {
    for segment in target {
        match segment {
            TargetSegment::Static(name) => {
                state.scan.roots.insert(normalize_root(name));
            },
            TargetSegment::Indexed { base, index } => {
                state.scan.roots.insert(normalize_root(base));
                collect_expr_roots(index, state, WalkMode::BUILD);
            },
            TargetSegment::Wildcard { base } => {
                state.scan.roots.insert(normalize_root(base));
            },
            TargetSegment::Slice { base, start, end } => {
                state.scan.roots.insert(normalize_root(base));
                collect_expr_roots(start, state, WalkMode::BUILD);
                collect_expr_roots(end, state, WalkMode::BUILD);
            },
        }
    }
}

fn collect_inline_item_roots(items: &[InlineItem], state: &mut ScanState, mode: WalkMode) {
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
                    collect_expr_roots(&arg.value, state, mode);
                }
                collect_property_roots(props, state, mode);
                for modifier in modifiers {
                    collect_expr_roots(&modifier.value, state, mode);
                }
                collect_inline_item_roots(children, state, mode);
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
                    collect_expr_roots(index, state, mode.without_alias());
                }
                for arg in positional_args {
                    collect_expr_roots(&arg.value, state, mode);
                }
                collect_property_roots(props, state, mode);
                for modifier in modifiers {
                    collect_expr_roots(&modifier.value, state, mode);
                }
                collect_inline_item_roots(children, state, mode);
            },
            InlineItem::ForLoop { iterable, body, .. } => {
                collect_expr_roots(iterable, state, mode);
                collect_inline_item_roots(body, state, mode);
            },
            // A slot marker references no actors; fills carry the slotted items.
            InlineItem::Expr(expr, _) => collect_expr_roots(expr, state, mode),
            InlineItem::ComponentBody(body) => collect_stmt_roots(body, state, mode),
            InlineItem::SlotMarker => {},
            InlineItem::SlotFill { items, .. } => {
                collect_inline_item_roots(items, state, mode);
            },
        }
    }
}

fn collect_stmt_roots(stmts: &[Stmt], state: &mut ScanState, mode: WalkMode) {
    for stmt in stmts {
        collect_single_stmt_roots(stmt, state, mode);
    }
}

fn collect_single_stmt_roots(stmt: &Stmt, state: &mut ScanState, mode: WalkMode) {
    match stmt {
        Stmt::LetDecl { value, .. } => collect_expr_roots(
            value,
            state,
            WalkMode {
                in_frame_expr: mode.in_frame_expr,
                can_alias_actor: true,
                suppress_frame_wildcard: false,
            },
        ),
        Stmt::ActorDecl {
            array_index,
            positional_args,
            props,
            modifiers,
            children,
            ..
        } => {
            if let Some(index) = array_index {
                collect_expr_roots(index, state, mode.without_alias());
            }
            for arg in positional_args {
                collect_expr_roots(&arg.value, state, mode);
            }
            collect_property_roots(props, state, mode);
            for modifier in modifiers {
                collect_expr_roots(&modifier.value, state, mode);
            }
            collect_inline_item_roots(children, state, mode);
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
                collect_expr_roots(expr, state, mode.without_alias());
            }
            for modifier in modifiers {
                collect_expr_roots(&modifier.value, state, mode);
            }
            collect_stmt_roots(body, state, mode);
        },
        Stmt::RelativeEndKeyframe {
            offset,
            modifiers,
            body,
            ..
        } => {
            if let Some(animatix_syntax::ast::Time::Expression(expr)) = offset {
                collect_expr_roots(expr, state, mode.without_alias());
            }
            for modifier in modifiers {
                collect_expr_roots(&modifier.value, state, mode);
            }
            collect_stmt_roots(body, state, mode);
        },
        Stmt::Assignment {
            target,
            property,
            value,
            modifiers,
            ..
        } => {
            collect_target_roots(target, state);
            if target.is_empty() && !property.is_empty() {
                state.scan.roots.insert(normalize_root(property));
            }
            collect_expr_roots(
                value,
                state,
                WalkMode {
                    in_frame_expr: mode.in_frame_expr,
                    can_alias_actor: true,
                    suppress_frame_wildcard: false,
                },
            );
            for modifier in modifiers {
                collect_expr_roots(&modifier.value, state, mode);
            }
        },
        Stmt::Sequence { body, .. } | Stmt::Block { body, .. } => {
            collect_stmt_roots(body, state, mode)
        },
        Stmt::Always { body, .. } => collect_stmt_roots(body, state, WalkMode::FRAME),
        Stmt::Stagger {
            modifiers, body, ..
        } => {
            for modifier in modifiers {
                collect_expr_roots(&modifier.value, state, mode);
            }
            collect_stmt_roots(body, state, mode);
        },
        Stmt::ReactiveBinding { target, value, .. } => {
            collect_target_roots(target, state);
            collect_expr_roots(value, state, WalkMode::FRAME);
        },
        Stmt::Conditional {
            condition,
            then_branch,
            else_branch,
            ..
        } => {
            collect_expr_roots(condition, state, mode.without_alias());
            collect_stmt_roots(then_branch, state, mode);
            if let Some(else_branch) = else_branch {
                collect_stmt_roots(else_branch, state, mode);
            }
        },
        Stmt::Match {
            scrutinee, arms, ..
        } => {
            collect_expr_roots(scrutinee, state, mode.without_alias());
            for (_, body) in arms {
                collect_stmt_roots(body, state, mode);
            }
        },
        Stmt::ForLoop {
            iterable,
            body,
            modifiers,
            ..
        } => {
            collect_expr_roots(iterable, state, mode);
            for modifier in modifiers {
                collect_expr_roots(&modifier.value, state, mode);
            }
            collect_stmt_roots(body, state, mode);
        },
        Stmt::ComponentDef(def, _) => {
            let prev = state.in_component_def;
            state.in_component_def = true;
            collect_stmt_roots(&def.body, state, WalkMode::BUILD);
            state.in_component_def = prev;
        },
        Stmt::FnDecl { name, body, .. } => {
            if !state.in_component_def {
                state.declared_fns.insert(name.clone());
            }
            let prev = state.current_fn.replace(FnFrameEffect::default());
            collect_stmt_roots(body, state, WalkMode::ALIAS);
            if let Some(effect) = state.current_fn.take() {
                if state.in_component_def {
                    state.method_effects.push(effect);
                } else {
                    state.fn_effects.insert(name.clone(), effect);
                }
            }
            state.current_fn = prev;
        },
        Stmt::Return {
            value: Some(value), ..
        } => collect_expr_roots(
            value,
            state,
            WalkMode {
                in_frame_expr: mode.in_frame_expr,
                can_alias_actor: true,
                suppress_frame_wildcard: false,
            },
        ),
        Stmt::Return { value: None, .. } | Stmt::Play { .. } | Stmt::Step { .. } => {},
        Stmt::Expr {
            expr, modifiers, ..
        } => {
            collect_expr_roots(expr, state, mode);
            for modifier in modifiers {
                collect_expr_roots(&modifier.value, state, mode);
            }
        },
        Stmt::Config { settings, .. } => collect_property_roots(settings, state, mode),
        Stmt::Scene { config, body, .. } => {
            collect_property_roots(config, state, mode);
            collect_stmt_roots(body, state, mode);
        },
    }
}

/// Collect every actor label root referenced by any expression in `stmts`,
/// whether `scene.stats.*` was referenced, whether `is_animating` was used,
/// and selective per-actor property access mappings.
pub(crate) fn scan_references(stmts: &[Stmt]) -> ReferenceScan {
    let mut state = ScanState::default();
    collect_stmt_roots(stmts, &mut state, WalkMode::BUILD);
    state.finish()
}

pub(super) fn scan_inline_references(items: &[InlineItem]) -> ReferenceScan {
    let mut state = ScanState::default();
    collect_inline_item_roots(items, &mut state, WalkMode::BUILD);
    state.finish()
}

impl crate::timeline::Timeline {
    pub(crate) fn merge_reference_scan(&mut self, scan: ReferenceScan) {
        if let Some(roots) = self.referenced_roots.as_mut() {
            let roots = std::sync::Arc::make_mut(roots);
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
        std::sync::Arc::make_mut(&mut self.wildcard_actors).extend(scan.wildcard_actors);
        std::sync::Arc::make_mut(&mut self.frame_wildcard_actors)
            .extend(scan.frame_wildcard_actors);
        self.has_opaque_frame_calls |= scan.has_opaque_frame_calls;
        let referenced_properties = std::sync::Arc::make_mut(&mut self.referenced_properties);
        for (label, properties) in scan.referenced_properties {
            referenced_properties.entry(label).or_default().extend(properties);
        }
    }
}

/// Collect every actor label root referenced by any expression in `stmts`.
#[cfg(test)]
pub(crate) fn collect_referenced_roots(stmts: &[Stmt]) -> HashSet<String> {
    scan_references(stmts).roots
}

#[cfg(test)]
#[path = "referenced_roots_tests.rs"]
mod tests;
