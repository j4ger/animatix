//! `CapturedEnv`: lexical-scope capture and merge into a render-time environment.

use super::{CapturedEnv, Environment, Value};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock};

static EMPTY_CAPTURED_MAP: LazyLock<Arc<HashMap<String, Value>>> =
    LazyLock::new(|| Arc::new(HashMap::new()));

impl CapturedEnv {
    /// Return the shared empty capture snapshot without allocating.
    pub fn empty() -> Self {
        CapturedEnv(Arc::clone(&EMPTY_CAPTURED_MAP))
    }

    /// Create a `CapturedEnv` containing only variables referenced by a closure body
    /// (plus any dotted actor properties under those roots), sharing the empty map when
    /// no free variables need capture.
    pub fn snapshot_for_vars(env: &Environment, vars: &HashSet<String>) -> Self {
        if vars.is_empty() {
            return Self::empty();
        }
        let matches_var = |key: &str| {
            vars.contains(key) || key.split_once('.').is_some_and(|(root, _)| vars.contains(root))
        };
        let mut captured = HashMap::new();
        if let Some(actors) = &env.seeded_actors {
            for var in vars {
                if !env.overrides.contains_key(var)
                    && let Some(value) = actors.get(var)
                {
                    captured.insert(var.clone(), value.clone());
                }
            }
        }
        if let Some(cap_base) = &env.captured_base {
            for (name, value) in cap_base.iter() {
                if !env.overrides.contains_key(name) && matches_var(name) {
                    captured.insert(name.clone(), value.clone());
                }
            }
        }
        for (name, value) in &env.overrides {
            if matches_var(name) {
                captured.insert(name.clone(), value.clone());
            }
        }
        for scope in env.let_scopes.borrow().iter() {
            for (name, value) in scope {
                if matches_var(name) {
                    captured.insert(name.clone(), value.clone());
                }
            }
        }
        if captured.is_empty() {
            return Self::empty();
        }
        CapturedEnv(Arc::new(captured))
    }

    /// Create a `CapturedEnv` from the environment's override layer.
    /// Captures the lexical scope at the point of closure creation,
    /// including any active LetChain scopes (innermost wins — see
    /// `push_let_scope`). Stdlib base values are NOT captured; invocation
    /// re-provides the caller's base.
    pub fn snapshot(env: &Environment) -> Self {
        let mut captured: HashMap<_, _> = env
            .effective_overrides()
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        for scope in env.let_scopes.borrow().iter() {
            // Inner let bindings shadow outer bindings and the override layer.
            captured.extend(scope.iter().cloned());
        }
        CapturedEnv(Arc::new(captured))
    }

    /// Merge this captured environment into a mutable environment at render
    /// time, so that captured variables are available during closure evaluation.
    ///
    /// # Precondition
    /// `env` should already carry the stdlib `base` Arc so that `NativeFn`
    /// values (e.g. colorscheme samplers) remain reachable inside the closure.
    /// Built-in math functions are exempt (they bypass the env lookup), but
    /// other runtime-provided `NativeFn`s depend on the base being present.
    /// In debug builds, call sites that evaluate closures assert this invariant
    /// (see `evaluate_call` in `utils.rs`).
    pub fn merge_into(&self, env: &mut Environment) {
        for (k, v) in self.0.iter() {
            env.set(k, v.clone());
        }
    }

    /// Merge captured variables only when the target env does not already
    /// define them, returning the keys that were inserted. Plot sampling uses
    /// this so frame-time values written by `always { freq = ... }` can shadow
    /// build-time closure captures, then removes only the newly inserted keys
    /// so captures do not leak between plot actors sharing one env.
    ///
    /// The presence test borrows (`get_ref`) instead of cloning — captures can
    /// be large lists (an FFT sample array captured by a plot closure), and the
    /// merge runs once per sample point.
    pub fn merge_missing_into(&self, env: &mut Environment) -> Vec<String> {
        let mut inserted = Vec::new();
        for (k, v) in self.0.iter() {
            if env.get_ref_excluding_canvas(k).is_none() {
                env.set(k, v.clone());
                inserted.push(k.clone());
            }
        }
        inserted
    }
}

impl std::fmt::Debug for CapturedEnv {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "CapturedEnv({:?})", self.0)
    }
}
