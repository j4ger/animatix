//! Dual-clock interaction state (`tau_ms`), contextual `pose` state machines,
//! `on` event handlers (`click`, `pointer_enter`, `pointer_leave`), Layer 6.5
//! pose override blending, and compile-time `FrameDeps` bitmask.

use std::collections::{HashMap, HashSet};

use animatix_syntax::ast::{AssignOp, Expr, OnEventKind, PoseVariant, Stmt, TargetSegment};

use crate::timeline::modifiers::FrameOverrides;
use crate::timeline::{Environment, Timeline, Value};

/// Default transition duration (in ms) when a pose assignment omits `[duration]`.
pub const DEFAULT_POSE_TRANSITION_MS: f64 = 200.0;

/// Live pointer state in scene coordinates (logical canvas units).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PointerState {
    /// Horizontal pointer position in logical canvas units.
    pub x: f64,
    /// Vertical pointer position in logical canvas units.
    pub y: f64,
    /// Whether the primary pointer button is currently pressed.
    pub down: bool,
}

/// Compile-time dependency bitmask describing whether a paused scene can settle
/// to 0 `requestAnimationFrame` ticks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameDeps(u8);

impl FrameDeps {
    /// Scene reads live `pointer.*` state in modifiers or expressions.
    pub const READS_POINTER: u8 = 1 << 0;
    /// Scene declares one or more `pose` state machines.
    pub const HAS_POSE: u8 = 1 << 1;
    /// Scene evaluates time-dependent expressions in `always` blocks.
    pub const HAS_TIME_EXPR: u8 = 1 << 2;
    /// Paused scene can settle to zero `requestAnimationFrame` ticks once transitions finish.
    pub const IS_IDLE_WHEN_PAUSED: u8 = 1 << 3;

    /// Construct a `FrameDeps` bitmask from raw flag bits.
    #[inline]
    pub const fn from_bits(bits: u8) -> Self {
        Self(bits)
    }

    /// Return the raw underlying flag bits.
    #[inline]
    pub const fn bits(self) -> u8 {
        self.0
    }

    /// Return `true` if all bits in `flag` are set.
    #[inline]
    pub const fn contains(self, flag: u8) -> bool {
        (self.0 & flag) != 0
    }

    /// Return `true` when the scene reads `pointer.*`.
    #[inline]
    pub const fn reads_pointer(self) -> bool {
        self.contains(Self::READS_POINTER)
    }

    /// Return `true` when the scene declares at least one `pose`.
    #[inline]
    pub const fn has_pose(self) -> bool {
        self.contains(Self::HAS_POSE)
    }

    /// Return `true` when the scene evaluates time-dependent `always` expressions.
    #[inline]
    pub const fn has_time_expr(self) -> bool {
        self.contains(Self::HAS_TIME_EXPR)
    }

    /// Return `true` when the scene can idle at 0 rAF ticks while paused.
    #[inline]
    pub const fn is_idle_when_paused(self) -> bool {
        self.contains(Self::IS_IDLE_WHEN_PAUSED)
    }
}

/// Compiled pose variant definition.
#[derive(Clone, Debug)]
pub struct PoseVariantDef {
    /// Variant identifier.
    pub name: String,
    /// Override statements applied when this variant is active.
    pub body: Vec<Stmt>,
}

/// Compiled `pose` state machine definition.
#[derive(Clone, Debug)]
pub struct PoseDef {
    /// Pose state machine identifier.
    pub name: String,
    /// Initial active variant name.
    pub initial: String,
    /// Declared variants belonging to this pose.
    pub variants: Vec<PoseVariantDef>,
}

impl PoseDef {
    /// Build a compiled `PoseDef` from parsed AST variants.
    pub fn from_ast(name: String, initial: String, variants: &[PoseVariant]) -> Self {
        Self {
            name,
            initial,
            variants: variants
                .iter()
                .map(|v| PoseVariantDef {
                    name: v.name.clone(),
                    body: v.body.clone(),
                })
                .collect(),
        }
    }

    /// Look up a variant definition by name.
    pub fn variant(&self, name: &str) -> Option<&PoseVariantDef> {
        self.variants.iter().find(|v| v.name == name)
    }

    /// Collect all actor target labels referenced across this pose's variants.
    pub fn target_labels(&self) -> HashSet<String> {
        let mut out = HashSet::new();
        for variant in &self.variants {
            collect_target_labels(&variant.body, &mut out);
        }
        out
    }
}

fn collect_target_labels(stmts: &[Stmt], out: &mut HashSet<String>) {
    for stmt in stmts {
        match stmt {
            Stmt::Assignment { target, .. } | Stmt::ReactiveBinding { target, .. } => {
                if !target.is_empty() {
                    let path =
                        target.iter().map(|seg| seg.label_str()).collect::<Vec<_>>().join(".");
                    out.insert(path);
                }
            },
            Stmt::Conditional {
                then_branch,
                else_branch,
                ..
            } => {
                collect_target_labels(then_branch, out);
                if let Some(el) = else_branch {
                    collect_target_labels(el, out);
                }
            },
            _ => {},
        }
    }
}

/// Compiled `on <event>(target) { ... }` handler definition.
#[derive(Clone, Debug)]
pub struct OnEventDef {
    /// Trigger event kind (`click`, `pointer_enter`, `pointer_leave`).
    pub event: OnEventKind,
    /// Dot-joined target actor label.
    pub target: String,
    /// Statements executed when the event fires on `target`.
    pub body: Vec<Stmt>,
}

impl OnEventDef {
    /// Build an `OnEventDef` from a parsed AST target path and handler body.
    pub fn from_ast(event: OnEventKind, target: &[TargetSegment], body: Vec<Stmt>) -> Self {
        let target_str = target.iter().map(|seg| seg.label_str()).collect::<Vec<_>>().join(".");
        Self {
            event,
            target: target_str,
            body,
        }
    }
}

/// An active smooth transition between pose variant weights on the `τ` clock.
///
/// Storing normalized `from_weights` instead of a single `from` variant name
/// guarantees continuous blending with zero visual snap during rapid
/// mid-transition retargeting (`A -> B -> C` or `A -> B -> A`).
#[derive(Clone, Debug)]
pub struct ActivePoseTransition {
    /// Normalized variant weights captured when the transition started.
    pub from_weights: Vec<(String, f64)>,
    /// Destination variant name.
    pub to: String,
    /// Interaction clock (`τ`) timestamp in milliseconds when the transition began.
    pub start_tau_ms: f64,
    /// Transition duration in milliseconds.
    pub duration_ms: f64,
}

impl ActivePoseTransition {
    /// Compute clamped transition progress in `[0.0, 1.0]` at `tau_ms`.
    pub fn progress(&self, tau_ms: f64) -> f64 {
        if self.duration_ms <= 0.0 {
            return 1.0;
        }
        ((tau_ms - self.start_tau_ms) / self.duration_ms).clamp(0.0, 1.0)
    }

    /// Return `true` once `tau_ms` has reached or passed the transition end time.
    pub fn is_complete(&self, tau_ms: f64) -> bool {
        tau_ms >= self.start_tau_ms + self.duration_ms
    }
}

/// Per-timeline runtime interaction state driven by the independent `τ` clock.
#[derive(Clone, Debug, Default)]
pub struct InteractionState {
    /// Monotonic interaction clock in milliseconds (advances independently of playback `t`).
    pub tau_ms: f64,
    /// Latest pointer coordinates and button state.
    pub pointer: PointerState,
    /// Label of the currently hovered interactive target, if any.
    pub hovered_target: Option<String>,
    /// Settled active variant per pose name.
    pub active_poses: HashMap<String, String>,
    /// In-flight pose transitions keyed by pose name.
    pub transitions: HashMap<String, ActivePoseTransition>,
}

impl InteractionState {
    /// Return normalized `(variant_name, weight)` pairs for `pose_name` at `self.tau_ms`.
    pub fn current_variant_weights(
        &self,
        pose_name: &str,
        default_variant: &str,
    ) -> Vec<(String, f64)> {
        if let Some(tr) = self.transitions.get(pose_name) {
            let p = tr.progress(self.tau_ms);
            if p >= 1.0 {
                return vec![(tr.to.clone(), 1.0)];
            }
            let mut weights: Vec<(String, f64)> = Vec::new();
            for (variant, w) in &tr.from_weights {
                let scaled = w * (1.0 - p);
                if scaled > 1e-6 {
                    add_weight(&mut weights, variant, scaled);
                }
            }
            if p > 1e-6 {
                add_weight(&mut weights, &tr.to, p);
            }
            normalize_weights(&mut weights);
            if weights.is_empty() {
                vec![(tr.to.clone(), 1.0)]
            } else {
                weights
            }
        } else {
            let active =
                self.active_poses.get(pose_name).map(String::as_str).unwrap_or(default_variant);
            vec![(active.to_string(), 1.0)]
        }
    }

    /// Return `true` if any pose transition has not yet finished at `self.tau_ms`.
    pub fn has_active_transitions(&self) -> bool {
        self.transitions.values().any(|tr| !tr.is_complete(self.tau_ms))
    }

    /// Prune completed transitions and commit their destination variant as active.
    pub fn prune_completed(&mut self) -> bool {
        let completed: Vec<(String, String)> = self
            .transitions
            .iter()
            .filter(|(_, tr)| tr.is_complete(self.tau_ms))
            .map(|(k, tr)| (k.clone(), tr.to.clone()))
            .collect();
        if completed.is_empty() {
            return false;
        }
        for (name, target) in completed {
            self.transitions.remove(&name);
            self.active_poses.insert(name, target);
        }
        true
    }
}

fn add_weight(weights: &mut Vec<(String, f64)>, name: &str, delta: f64) {
    if let Some((_, existing)) = weights.iter_mut().find(|(k, _)| k == name) {
        *existing += delta;
    } else {
        weights.push((name.to_string(), delta));
    }
}

fn normalize_weights(weights: &mut [(String, f64)]) {
    let sum: f64 = weights.iter().map(|(_, w)| *w).sum();
    if sum > 0.0 && (sum - 1.0).abs() > 1e-9 {
        for (_, w) in weights.iter_mut() {
            *w /= sum;
        }
    }
}

/// Blend a set of `(value, weight)` samples for a single property override.
pub fn blend_weighted_pose_values(values: &[(&Value, f64)]) -> Value {
    if values.len() == 1 {
        return values[0].0.clone();
    }
    let Some((first, _)) = values.first() else {
        return Value::Num(0.0);
    };
    match first {
        Value::Num(_) => {
            let mut sum = 0.0;
            let mut w_sum = 0.0;
            for (v, w) in values {
                if let Value::Num(n) = v {
                    sum += n * w;
                    w_sum += w;
                }
            }
            Value::Num(if w_sum > 0.0 { sum / w_sum } else { 0.0 })
        },
        Value::Vec2(_) => {
            let mut acc = [0.0f64; 2];
            let mut w_sum = 0.0;
            for (v, w) in values {
                if let Value::Vec2(arr) = v {
                    acc[0] += arr[0] * w;
                    acc[1] += arr[1] * w;
                    w_sum += w;
                }
            }
            let inv = if w_sum > 0.0 { 1.0 / w_sum } else { 0.0 };
            Value::Vec2([acc[0] * inv, acc[1] * inv])
        },
        Value::Vec3(_) => {
            let mut acc = [0.0f64; 3];
            let mut w_sum = 0.0;
            for (v, w) in values {
                if let Value::Vec3(arr) = v {
                    for i in 0..3 {
                        acc[i] += arr[i] * w;
                    }
                    w_sum += w;
                }
            }
            let inv = if w_sum > 0.0 { 1.0 / w_sum } else { 0.0 };
            Value::Vec3([acc[0] * inv, acc[1] * inv, acc[2] * inv])
        },
        Value::Color(_) => {
            let mut acc = [0.0f64; 4];
            let mut w_sum = 0.0;
            for (v, w) in values {
                if let Value::Color(arr) = v {
                    for i in 0..4 {
                        acc[i] += arr[i] * w;
                    }
                    w_sum += w;
                }
            }
            let inv = if w_sum > 0.0 { 1.0 / w_sum } else { 0.0 };
            Value::Color([acc[0] * inv, acc[1] * inv, acc[2] * inv, acc[3] * inv])
        },
        _ => values
            .iter()
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(v, _)| (*v).clone())
            .unwrap_or_else(|| (*first).clone()),
    }
}

/// Evaluate a condition inside a `pose` event handler.
///
/// The RHS identifier of `pose_var == variant_name` is treated as a literal
/// variant name so it is never shadowed by another pose variable with the same name.
fn eval_pose_cond(
    cond: &Expr,
    pose_defs: &[PoseDef],
    state: &InteractionState,
    env: &Environment,
) -> bool {
    match cond {
        Expr::Binary(left, op, right) => {
            if let (Expr::Ident(lhs_name), Expr::Ident(rhs_name)) = (left.as_ref(), right.as_ref())
                && let Some(def) = pose_defs.iter().find(|d| d.name == *lhs_name)
            {
                let current = state
                    .active_poses
                    .get(&def.name)
                    .map(String::as_str)
                    .unwrap_or(def.initial.as_str());
                return match op {
                    animatix_syntax::ast::BinaryOp::Eq => current == rhs_name,
                    animatix_syntax::ast::BinaryOp::Neq => current != rhs_name,
                    _ => false,
                };
            }
            matches!(crate::timeline::evaluate_expr(cond, env), Ok(Value::Bool(true)))
        },
        _ => matches!(crate::timeline::evaluate_expr(cond, env), Ok(Value::Bool(true))),
    }
}

fn transition_duration_from_modifiers(modifiers: &[animatix_syntax::ast::Modifier]) -> f64 {
    for m in modifiers {
        let is_duration = m.name.is_none() || m.name.as_deref() == Some("duration");
        if is_duration {
            match &m.value {
                Expr::Duration(seconds) => return seconds * 1000.0,
                Expr::Num(seconds) if m.name.as_deref() == Some("duration") => {
                    return seconds * 1000.0;
                },
                _ => {},
            }
        }
    }
    DEFAULT_POSE_TRANSITION_MS
}

/// Execute statements inside an `on` event handler body, updating `state`.
fn exec_pose_stmt(
    stmt: &Stmt,
    pose_defs: &[PoseDef],
    state: &mut InteractionState,
    env: &Environment,
) -> bool {
    match stmt {
        Stmt::Assignment {
            target,
            property,
            op: AssignOp::Set,
            value,
            modifiers,
            ..
        } if target.is_empty() => {
            let Some(def) = pose_defs.iter().find(|d| d.name == *property) else {
                return false;
            };
            let next_variant = match value {
                Expr::Ident(name) => name.clone(),
                Expr::Str(name) => name.clone(),
                _ => return false,
            };
            // Validate variant exists on the pose definition before transitioning.
            if def.variant(&next_variant).is_none() {
                tracing::warn!(
                    "pose '{}': ignoring transition to unknown variant '{}'",
                    def.name,
                    next_variant
                );
                return false;
            }
            let from_weights = state.current_variant_weights(&def.name, &def.initial);
            let duration_ms = transition_duration_from_modifiers(modifiers);
            state.active_poses.insert(def.name.clone(), next_variant.clone());
            if duration_ms > 0.0 {
                state.transitions.insert(
                    def.name.clone(),
                    ActivePoseTransition {
                        from_weights,
                        to: next_variant,
                        start_tau_ms: state.tau_ms,
                        duration_ms,
                    },
                );
            } else {
                state.transitions.remove(&def.name);
            }
            true
        },
        Stmt::Conditional {
            condition,
            then_branch,
            else_branch,
            ..
        } => {
            let branch = if eval_pose_cond(condition, pose_defs, state, env) {
                Some(then_branch.as_slice())
            } else {
                else_branch.as_deref()
            };
            let mut changed = false;
            if let Some(stmts) = branch {
                for s in stmts {
                    changed |= exec_pose_stmt(s, pose_defs, state, env);
                }
            }
            changed
        },
        _ => false,
    }
}

/// Check if an expression references `pointer` or `t`.
fn expr_scan_deps(expr: &Expr, reads_pointer: &mut bool, has_time: &mut bool) {
    use animatix_syntax::visit::{AstVisitor, walk_expr};
    struct DepVisitor<'a> {
        reads_pointer: &'a mut bool,
        has_time: &'a mut bool,
    }
    impl<'ast> AstVisitor<'ast> for DepVisitor<'_> {
        fn visit_expr(&mut self, expr: &'ast Expr) {
            match expr {
                Expr::Ident(name) if name == "pointer" => *self.reads_pointer = true,
                Expr::Path(parts) if parts.first().map(|s| s.as_str()) == Some("pointer") => {
                    *self.reads_pointer = true;
                },
                Expr::Ident(name) if name == "t" => *self.has_time = true,
                Expr::Field(base, _) => {
                    if matches!(base.as_ref(), Expr::Ident(n) if n == "pointer") {
                        *self.reads_pointer = true;
                        return;
                    }
                    walk_expr(self, expr);
                },
                _ => walk_expr(self, expr),
            }
        }
    }
    let mut visitor = DepVisitor {
        reads_pointer,
        has_time,
    };
    visitor.visit_expr(expr);
}

impl Timeline {
    /// Register a `Stmt::PoseDecl` during build.
    pub(crate) fn register_pose_decl(
        &mut self,
        name: &str,
        initial: &str,
        variants: &[PoseVariant],
    ) {
        let def = PoseDef::from_ast(name.to_string(), initial.to_string(), variants);
        for target in def.target_labels() {
            self.pose_targets.insert(target);
        }
        if let Some(existing) = self.pose_defs.iter_mut().find(|d| d.name == name) {
            *existing = def;
        } else {
            self.pose_defs.push(def);
        }
        self.invalidate_frame_cache();
    }

    /// Register a `Stmt::OnEvent` handler during build.
    pub(crate) fn register_on_event(
        &mut self,
        event: OnEventKind,
        target: &[TargetSegment],
        body: Vec<Stmt>,
    ) {
        self.on_events.push(OnEventDef::from_ast(event, target, body));
    }

    /// Read-only access to the interaction state.
    pub fn interaction(&self) -> std::cell::Ref<'_, InteractionState> {
        self.eval_caches.interaction.borrow()
    }

    /// Mutable access to the interaction state; performs lightweight invalidation
    /// preserving structural caches and last-painted `hit_regions`.
    pub fn interaction_mut(&self) -> std::cell::RefMut<'_, InteractionState> {
        self.invalidate_interaction_frame();
        self.eval_caches.interaction.borrow_mut()
    }

    /// Return the active variant name for a pose state machine.
    pub fn active_pose(&self, name: &str) -> Option<String> {
        let def = self.pose_defs.iter().find(|d| d.name == name)?;
        Some(
            self.eval_caches
                .interaction
                .borrow()
                .active_poses
                .get(name)
                .cloned()
                .unwrap_or_else(|| def.initial.clone()),
        )
    }

    /// Whether the timeline declares any interactive `on` event handlers.
    pub fn has_on_events(&self) -> bool {
        !self.on_events.is_empty()
    }

    /// Whether any pose transition is currently animating on the `τ` clock.
    pub fn has_active_pose_transitions(&self) -> bool {
        self.eval_caches.interaction.borrow().has_active_transitions()
    }

    /// Scan `always` modifier statements for `pointer` and `t` dependencies.
    pub(crate) fn scan_modifier_deps(stmts: &[Stmt]) -> (bool, bool) {
        let mut reads_pointer = false;
        let mut has_time = false;
        for stmt in stmts {
            use animatix_syntax::visit::{AstVisitor, walk_stmt};
            struct StmtDepVisitor<'a> {
                reads_pointer: &'a mut bool,
                has_time: &'a mut bool,
            }
            impl<'ast> AstVisitor<'ast> for StmtDepVisitor<'_> {
                fn visit_expr(&mut self, expr: &'ast Expr) {
                    expr_scan_deps(expr, self.reads_pointer, self.has_time);
                }
            }
            let mut v = StmtDepVisitor {
                reads_pointer: &mut reads_pointer,
                has_time: &mut has_time,
            };
            walk_stmt(&mut v, stmt);
        }
        (reads_pointer, has_time)
    }

    /// Compile-time dependency summary for player 0-`rAF` idle settling.
    pub fn frame_deps(&self) -> FrameDeps {
        let (mut reads_pointer, mut has_time) =
            (self.modifiers_read_pointer, self.modifiers_read_time);
        if !self.modifiers.is_empty() {
            let (rp, ht) = Self::scan_modifier_deps(&self.modifiers);
            reads_pointer |= rp;
            has_time |= ht;
        }
        let has_pose = !self.pose_defs.is_empty();
        let active_transitions = self.has_active_pose_transitions();
        let mut bits = 0u8;
        if reads_pointer {
            bits |= FrameDeps::READS_POINTER;
        }
        if has_pose {
            bits |= FrameDeps::HAS_POSE;
        }
        if has_time {
            bits |= FrameDeps::HAS_TIME_EXPR;
        }
        // When paused, a scene is idle unless it has active pose transitions.
        if !active_transitions {
            bits |= FrameDeps::IS_IDLE_WHEN_PAUSED;
        }
        FrameDeps::from_bits(bits)
    }

    /// Update pointer position/button state without dispatching a discrete event.
    pub fn update_pointer(&self, x: f64, y: f64, down: bool) {
        let changed = {
            let mut state = self.eval_caches.interaction.borrow_mut();
            let prev = state.pointer;
            state.pointer = PointerState { x, y, down };
            prev != state.pointer
        };
        if changed && self.frame_deps().reads_pointer() {
            self.invalidate_interaction_frame();
        }
    }

    /// Advance the independent interaction clock `τ` by `dt_ms`.
    /// Returns `true` if any active pose transition progressed or completed.
    pub fn advance_tau(&self, dt_ms: f64) -> bool {
        let (was_active, completed) = {
            let mut state = self.eval_caches.interaction.borrow_mut();
            let active = state.has_active_transitions();
            if dt_ms > 0.0 && dt_ms.is_finite() {
                state.tau_ms += dt_ms;
            }
            let done = state.prune_completed();
            (active, done)
        };
        if was_active || completed {
            self.invalidate_interaction_frame();
            return true;
        }
        false
    }

    /// Dispatch a pointer event (`click`, `pointer_enter`, `pointer_leave`, or move)
    /// against the last-painted `hit_regions`.
    pub fn dispatch_pointer_event(&self, event: &str, x: f64, y: f64, down: bool) -> bool {
        let hit_label = self.hit_test_label(x, y);
        let mut state = self.eval_caches.interaction.borrow_mut();
        state.pointer = PointerState { x, y, down };

        let mut changed = false;
        let prev_hover = state.hovered_target.clone();
        if matches!(
            event,
            "pointer_move" | "pointermove" | "move" | "pointer_enter" | "pointer_leave"
        ) && prev_hover != hit_label
        {
            if let Some(prev) = prev_hover.as_deref() {
                changed |= self.fire_handlers(OnEventKind::PointerLeave, prev, &mut state);
            }
            if let Some(next) = hit_label.as_deref() {
                changed |= self.fire_handlers(OnEventKind::PointerEnter, next, &mut state);
            }
            state.hovered_target = hit_label.clone();
        }
        match event {
            "click" | "pointerdown" => {
                if let Some(label) = hit_label.as_deref() {
                    changed |= self.fire_handlers(OnEventKind::Click, label, &mut state);
                }
            },
            "pointer_enter" => {
                if let Some(label) = hit_label.as_deref() {
                    changed |= self.fire_handlers(OnEventKind::PointerEnter, label, &mut state);
                }
            },
            "pointer_leave" => {
                if let Some(prev) = prev_hover.as_deref() {
                    changed |= self.fire_handlers(OnEventKind::PointerLeave, prev, &mut state);
                }
                state.hovered_target = None;
            },
            _ => {},
        }
        drop(state);

        if changed || self.frame_deps().reads_pointer() {
            self.invalidate_interaction_frame();
        }
        changed
    }

    fn hit_test_label(&self, x: f64, y: f64) -> Option<String> {
        let pt = kurbo::Point::new(x, y);
        let regions = self.eval_caches.hit_regions.borrow();
        // Iterate front-to-back (reverse paint order).
        for region in regions.iter().rev() {
            if region.layout_bounds.contains(pt)
                && let Some(label) = self.world.label(region.actor)
            {
                return Some(label.to_string());
            }
        }
        None
    }

    fn fire_handlers(
        &self,
        kind: OnEventKind,
        hit_label: &str,
        state: &mut InteractionState,
    ) -> bool {
        let mut changed = false;
        for handler in &self.on_events {
            if handler.event != kind {
                continue;
            }
            if !target_matches_label(&handler.target, hit_label) {
                continue;
            }
            for stmt in &handler.body {
                changed |= exec_pose_stmt(stmt, &self.pose_defs, state, &self.env);
            }
        }
        changed
    }

    /// Layer 6.5: apply active and blending `pose` property overrides into `frame_overrides`.
    pub(crate) fn apply_pose_overrides(&self, env: &Environment, overrides: &mut FrameOverrides) {
        if self.pose_defs.is_empty() {
            return;
        }
        let state = self.eval_caches.interaction.borrow();
        for def in &self.pose_defs {
            let weights = state.current_variant_weights(&def.name, &def.initial);
            // Collect per-(label, property) weighted samples across active variants.
            let mut accum: HashMap<(String, String), Vec<(Value, f64)>> = HashMap::new();
            for (variant_name, weight) in &weights {
                if *weight <= 0.0 {
                    continue;
                }
                let Some(variant) = def.variant(variant_name) else {
                    continue;
                };
                for stmt in &variant.body {
                    if let Stmt::Assignment {
                        target,
                        property,
                        value,
                        ..
                    } = stmt
                        && !target.is_empty()
                        && let Ok(val) = crate::timeline::evaluate_expr(value, env)
                    {
                        let label =
                            target.iter().map(|seg| seg.label_str()).collect::<Vec<_>>().join(".");
                        accum.entry((label, property.clone())).or_default().push((val, *weight));
                    }
                }
            }
            for ((label, prop), samples) in accum {
                let refs: Vec<(&Value, f64)> = samples.iter().map(|(v, w)| (v, *w)).collect();
                let blended = blend_weighted_pose_values(&refs);
                overrides.set_by_world_label(&self.world, &label, &prop, blended);
            }
        }
    }

    /// Match a pose target label against a potentially nested/indexed actor label.
    pub(crate) fn is_targeted_by_pose(&self, label: &str) -> bool {
        if self.pose_targets.is_empty() {
            return false;
        }
        if self.pose_targets.contains(label) {
            return true;
        }
        let leaf = label.rsplit('.').next().unwrap_or(label);
        for target in &self.pose_targets {
            if let Some(rest) = label.strip_prefix(target.as_str())
                && (rest.starts_with("__") || rest.starts_with('.'))
            {
                return true;
            }
            if target.rsplit('.').next() == Some(leaf) && leaf != label {
                return true;
            }
        }
        false
    }
}

fn target_matches_label(target: &str, label: &str) -> bool {
    if target == label {
        return true;
    }
    if let Some(rest) = label.strip_prefix(target)
        && (rest.starts_with("__") || rest.starts_with('.'))
    {
        return true;
    }
    false
}
