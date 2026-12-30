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
//! Default recursion delegates to [`AstVisitor`] (`walk_stmt`, `walk_expr`,
//! `walk_inline_item`, `walk_target_segment`), which stays exhaustive over AST
//! variants so newly added syntax cannot silently escape collection.

use std::collections::{HashMap, HashSet, VecDeque};

use animatix_core::callable::{CallablePhase, CallableType};
use animatix_syntax::ast::{CallArgument, Expr, InlineItem, Property, Stmt, TargetSegment, Time};
use animatix_syntax::visit::{
    AstVisitor, walk_expr, walk_inline_item, walk_stmt, walk_target_segment,
};

/// Pre-scan results of the expanded AST for property and state queries.
#[derive(Clone, Debug, Default)]
pub(crate) struct ReferenceScan {
    /// Actor labels referenced anywhere in the AST (statements, actions, expressions).
    pub roots: HashSet<String>,
    /// Whether `scene.stats.*` was referenced.
    pub stats_used: bool,
    /// Whether `is_animating` or a property reference (`&actor.prop`) was used.
    pub is_animating_used: bool,
    /// Whether any `.faces` field or `.face(...)` method was referenced in the AST.
    pub faces_referenced: bool,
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

impl Default for WalkMode {
    fn default() -> Self {
        Self::BUILD
    }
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

    fn with_alias(self) -> Self {
        Self {
            in_frame_expr: self.in_frame_expr,
            can_alias_actor: true,
            suppress_frame_wildcard: false,
        }
    }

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
    mode: WalkMode,
    declared_fns: HashSet<String>,
    tainted_fn_names: HashSet<String>,
    fn_effects: HashMap<String, FnFrameEffect>,
    method_effects: Vec<FnFrameEffect>,
    current_fn: Option<FnFrameEffect>,
    in_component_def: bool,
    frame_called_fns: HashSet<String>,
    frame_method_called: bool,
}

impl ScanState {
    fn taint_fn_name(&mut self, name: &str) {
        self.tainted_fn_names.insert(name.to_string());
        self.declared_fns.remove(name);
        self.fn_effects.remove(name);
    }

    fn merge_fn_effect(&mut self, name: String, effect: FnFrameEffect) {
        let entry = self.fn_effects.entry(name).or_default();
        entry.frame_wildcards.extend(effect.frame_wildcards);
        entry.calls_opaque |= effect.calls_opaque;
        entry.callees.extend(effect.callees);
    }

    fn with_mode(&mut self, mode: WalkMode, f: impl FnOnce(&mut Self)) {
        let prev = self.mode;
        self.mode = mode;
        f(self);
        self.mode = prev;
    }

    fn visit_stmts(&mut self, stmts: &[Stmt]) {
        for stmt in stmts {
            self.visit_stmt(stmt);
        }
    }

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

    fn visit_call(&mut self, callee: &Expr, args: &[CallArgument]) {
        let mode = self.mode;
        let callee_name = callee.callable_name();
        if callee_name
            .as_deref()
            .is_some_and(|name| name == "is_animating" || name == "std::is_animating")
        {
            self.scan.is_animating_used = true;
        }
        if callee_name.as_deref().is_some_and(|name| {
            name == "face"
                || name == "std::face"
                || name == "faces"
                || name.ends_with(".face")
                || name.ends_with(".faces")
        }) {
            self.scan.faces_referenced = true;
        }
        if let Expr::Field(receiver, field) = callee {
            if field == "face" || field == "faces" {
                self.scan.faces_referenced = true;
            }
            let receiver_mode = mode.with_alias();
            self.with_mode(receiver_mode, |this| this.visit_expr(receiver));
            if let Some(root) = receiver.callable_name() {
                let path = format!("{root}.{field}");
                if path == "scene.stats" || path.starts_with("scene.stats.") {
                    self.scan.stats_used = true;
                }
                collect_path_references(path.split('.'), &mut self.scan);
                // Keep only the top-level root (matching `wildcard_actors`), never dotted descendants
                // like `slow.graph` whose `.at` would otherwise be injected twice into `graph.map`.
                let top_root = root.split('.').next().unwrap_or(&root);
                self.record_frame_wildcard(top_root, receiver_mode);
            }
            if mode.in_frame_expr || self.current_fn.is_some() {
                self.frame_method_called = true;
            }
        } else if matches!(callee, Expr::Index(..)) {
            // Indexed method calls resolve dynamically; preserve frame wildcard tracking.
            let receiver_mode = mode.with_alias();
            self.with_mode(receiver_mode, |this| this.visit_expr(callee));
            if mode.in_frame_expr || self.current_fn.is_some() {
                self.frame_method_called = true;
            }
        } else if let Some(name) = callee_name.as_deref() {
            self.record_frame_call(name, mode);
        } else {
            self.record_opaque_frame_call(mode);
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
                self.scan.roots.insert(name.clone());
                continue;
            }
            self.with_mode(arg_mode, |this| this.visit_expr(&arg.value));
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

impl<'ast> AstVisitor<'ast> for ScanState {
    fn visit_property(&mut self, prop: &'ast Property) {
        if matches!(prop.name.as_str(), "func" | "curve" | "field" | "surface")
            && let Expr::Ident(fn_name) = &prop.value
            && !is_known_standard_callable(fn_name)
        {
            self.frame_called_fns.insert(fn_name.clone());
        }
        self.visit_expr(&prop.value);
    }

    fn visit_target_segment(&mut self, segment: &'ast TargetSegment) {
        let label = segment.label_str();
        if is_faces_path(label) {
            self.scan.faces_referenced = true;
        }
        self.scan.roots.insert(normalize_root(label));
        self.with_mode(WalkMode::BUILD, |this| walk_target_segment(this, segment));
    }

    fn visit_inline_item(&mut self, item: &'ast InlineItem) {
        if let InlineItem::Labeled {
            array_index: Some(index),
            positional_args,
            props,
            modifiers,
            children,
            ..
        } = item
        {
            self.with_mode(self.mode.without_alias(), |this| this.visit_expr(index));
            for arg in positional_args {
                self.visit_expr(&arg.value);
            }
            for prop in props {
                self.visit_property(prop);
            }
            for modifier in modifiers {
                self.visit_modifier(modifier);
            }
            for child in children {
                self.visit_inline_item(child);
            }
            return;
        }
        walk_inline_item(self, item);
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        let mode = self.mode;
        match expr {
            Expr::Ident(name) => {
                if name.starts_with("scene.stats") {
                    self.scan.stats_used = true;
                }
                if is_faces_path(name) {
                    self.scan.faces_referenced = true;
                }
                if name.contains('.') {
                    collect_path_references(name.split('.'), &mut self.scan);
                } else {
                    self.scan.roots.insert(name.clone());
                    self.scan.wildcard_actors.insert(name.clone());
                    self.record_frame_wildcard(name, mode);
                }
            },
            Expr::Path(parts) => {
                if parts.len() >= 2 && parts[0] == "scene" && parts[1] == "stats" {
                    self.scan.stats_used = true;
                }
                if parts.iter().any(|part| is_faces_path(part)) {
                    self.scan.faces_referenced = true;
                }
                if parts.len() >= 2 {
                    collect_path_references(
                        parts.iter().flat_map(|part| part.split('.')),
                        &mut self.scan,
                    );
                } else if let Some(first) = parts.first() {
                    let root = normalize_root(first);
                    self.scan.roots.insert(root.clone());
                    self.scan.wildcard_actors.insert(root.clone());
                    self.record_frame_wildcard(&root, mode);
                }
            },
            Expr::Index(container, index) => {
                self.visit_expr(container);
                self.with_mode(mode.without_alias(), |this| this.visit_expr(index));
            },
            Expr::Binary(..) => {
                self.with_mode(mode.without_alias(), |this| walk_expr(this, expr));
            },
            Expr::Unary(op, _) => {
                if *op == animatix_syntax::ast::UnaryOp::Ref {
                    self.scan.is_animating_used = true;
                }
                self.with_mode(mode.without_alias(), |this| walk_expr(this, expr));
            },
            // The function name resolves against the stdlib / user fns in the base
            // environment, not against actor tracks; arguments may reference actors.
            Expr::Call(callee, args) => self.visit_call(callee, args),
            Expr::Field(receiver, field) => {
                if field == "faces" {
                    self.scan.faces_referenced = true;
                }
                let receiver_mode = if receiver.callable_name().is_some() {
                    mode.suppress_frame_wildcard()
                } else {
                    mode
                };
                self.with_mode(receiver_mode, |this| this.visit_expr(receiver));
                if let Some(root) = receiver.callable_name() {
                    let path = format!("{root}.{field}");
                    if path == "scene.stats" || path.starts_with("scene.stats.") {
                        self.scan.stats_used = true;
                    }
                    collect_path_references(path.split('.'), &mut self.scan);
                }
            },
            Expr::Timeline(plan) | Expr::Sequence(plan) => {
                self.with_mode(WalkMode::BUILD, |this| this.visit_stmts(&plan.statements));
            },
            Expr::Stagger { modifiers, plan } => {
                self.with_mode(WalkMode::BUILD, |this| {
                    for modifier in modifiers {
                        this.visit_modifier(modifier);
                    }
                    this.visit_stmts(&plan.statements);
                });
            },
            Expr::Closure(_, body) => {
                self.with_mode(WalkMode::FRAME, |this| this.visit_expr(body));
            },
            Expr::LetChain(bindings, tail) => {
                let binding_mode = mode.with_alias();
                for (_, value) in bindings {
                    self.with_mode(binding_mode, |this| this.visit_expr(value));
                }
                self.visit_expr(tail);
            },
            Expr::Conditional(condition, then_expr, else_expr) => {
                self.with_mode(mode.without_alias(), |this| this.visit_expr(condition));
                self.visit_expr(then_expr);
                self.visit_expr(else_expr);
            },
            Expr::Match(scrutinee, arms) => {
                self.with_mode(mode.without_alias(), |this| this.visit_expr(scrutinee));
                for (_, body) in arms {
                    self.visit_expr(body);
                }
            },
            _ => walk_expr(self, expr),
        }
    }

    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        let mode = self.mode;
        match stmt {
            Stmt::LetDecl { name, value, .. } => {
                if !self.in_component_def && self.current_fn.is_none() {
                    if let Expr::Closure(_, body) = value {
                        if !self.tainted_fn_names.contains(name) {
                            self.declared_fns.insert(name.clone());
                            let prev = self.current_fn.replace(FnFrameEffect::default());
                            self.with_mode(WalkMode::ALIAS, |this| this.visit_expr(body));
                            if let Some(effect) = self.current_fn.take() {
                                self.merge_fn_effect(name.clone(), effect);
                            }
                            self.current_fn = prev;
                            return;
                        }
                    } else {
                        self.taint_fn_name(name);
                    }
                }
                self.with_mode(mode.with_alias(), |this| walk_stmt(this, stmt));
            },
            Stmt::Return { value: Some(_), .. } => {
                self.with_mode(mode.with_alias(), |this| walk_stmt(this, stmt));
            },
            Stmt::ActorDecl {
                array_index: Some(index),
                positional_args,
                props,
                modifiers,
                children,
                ..
            } => {
                self.with_mode(mode.without_alias(), |this| this.visit_expr(index));
                for arg in positional_args {
                    self.visit_expr(&arg.value);
                }
                for prop in props {
                    self.visit_property(prop);
                }
                for modifier in modifiers {
                    self.visit_modifier(modifier);
                }
                for child in children {
                    self.visit_inline_item(child);
                }
            },
            Stmt::PublicProp { .. } => {},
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
                if let Time::Expression(expr) = time {
                    self.with_mode(mode.without_alias(), |this| this.visit_expr(expr));
                }
                for modifier in modifiers {
                    self.visit_modifier(modifier);
                }
                self.visit_stmts(body);
            },
            Stmt::RelativeEndKeyframe {
                offset,
                modifiers,
                body,
                ..
            } => {
                if let Some(Time::Expression(expr)) = offset {
                    self.with_mode(mode.without_alias(), |this| this.visit_expr(expr));
                }
                for modifier in modifiers {
                    self.visit_modifier(modifier);
                }
                self.visit_stmts(body);
            },
            Stmt::Assignment {
                target,
                property,
                value,
                modifiers,
                ..
            } => {
                for segment in target {
                    self.visit_target_segment(segment);
                }
                if is_faces_path(property) {
                    self.scan.faces_referenced = true;
                }
                if target.is_empty() && !property.is_empty() {
                    let root = normalize_root(property);
                    if !self.in_component_def
                        && self.current_fn.is_none()
                        && !property.contains('.')
                    {
                        self.taint_fn_name(property);
                    }
                    self.scan.roots.insert(root);
                }
                self.with_mode(mode.with_alias(), |this| this.visit_expr(value));
                for modifier in modifiers {
                    self.visit_modifier(modifier);
                }
            },
            Stmt::Block { body, .. } => self.visit_stmts(body),
            Stmt::Always { .. } => self.with_mode(WalkMode::FRAME, |this| walk_stmt(this, stmt)),
            Stmt::Evolve {
                modifiers, body, ..
            } => {
                self.with_mode(WalkMode::BUILD, |this| {
                    for modifier in modifiers {
                        this.visit_modifier(modifier);
                    }
                    this.visit_stmts(body);
                });
            },
            Stmt::StateDecl { name, value, .. } => {
                if !self.in_component_def && self.current_fn.is_none() {
                    self.taint_fn_name(name);
                }
                self.with_mode(mode.without_alias(), |this| this.visit_expr(value));
            },
            Stmt::ReactiveBinding { target, value, .. } => {
                for segment in target {
                    self.visit_target_segment(segment);
                }
                self.with_mode(WalkMode::FRAME, |this| this.visit_expr(value));
            },
            Stmt::Conditional {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                self.with_mode(mode.without_alias(), |this| this.visit_expr(condition));
                self.visit_stmts(then_branch);
                if let Some(else_branch) = else_branch {
                    self.visit_stmts(else_branch);
                }
            },
            Stmt::Match {
                scrutinee, arms, ..
            } => {
                self.with_mode(mode.without_alias(), |this| this.visit_expr(scrutinee));
                for (_, body) in arms {
                    self.visit_stmts(body);
                }
            },
            Stmt::ComponentDef(def, _) => {
                let prev = self.in_component_def;
                self.in_component_def = true;
                self.with_mode(WalkMode::BUILD, |this| this.visit_stmts(&def.body));
                self.in_component_def = prev;
            },
            Stmt::FnDecl { name, body, .. } => {
                let track_top_fn = !self.in_component_def && !self.tainted_fn_names.contains(name);
                if track_top_fn {
                    self.declared_fns.insert(name.clone());
                }
                let prev = self.current_fn.replace(FnFrameEffect::default());
                self.with_mode(WalkMode::ALIAS, |this| this.visit_stmts(body));
                if let Some(effect) = self.current_fn.take() {
                    if self.in_component_def {
                        self.method_effects.push(effect);
                    } else if track_top_fn {
                        self.merge_fn_effect(name.clone(), effect);
                    }
                }
                self.current_fn = prev;
            },
            _ => walk_stmt(self, stmt),
        }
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
fn is_faces_path(path: &str) -> bool {
    path == "faces" || path.contains(".faces.") || path.ends_with(".faces")
}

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

/// Collect every actor label root referenced by any expression in `stmts`,
/// whether `scene.stats.*` was referenced, whether `is_animating` was used,
/// and selective per-actor property access mappings.
pub(crate) fn scan_references(stmts: &[Stmt]) -> ReferenceScan {
    let mut state = ScanState::default();
    state.visit_stmts(stmts);
    state.finish()
}

pub(super) fn scan_inline_references(items: &[InlineItem]) -> ReferenceScan {
    let mut state = ScanState::default();
    for item in items {
        state.visit_inline_item(item);
    }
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
        self.faces_referenced |= scan.faces_referenced;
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
