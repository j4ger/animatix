//! Block-level content-hash cache for `evolve` simulation baking.
//!
//! During GUI hot-reload or repeated builds of the same scene, edits to
//! unrelated styling, comments, keyframes, or actors above an `evolve` block
//! change source spans without changing the simulation inputs. [`EvolveBakeCache`]
//! hashes each block's span-normalized AST, captured free variables, referenced
//! pure user functions, baking configuration, and upstream coupled block hashes
//! (Merkle chaining) so unchanged blocks reuse their `Arc`-backed [`BakedSeries`]
//! in O(1) without re-lowering or re-integrating.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Mutex;

use animatix_syntax::ast_hash::{self, CanonicalHasher, Fnv1a128};

use crate::ast::{Expr, Stmt, TargetSegment};
use crate::timeline::env::{Environment, Value};

use super::series::BakedSeries;
use super::{EvolveBakeConfig, PendingEvolveBlock};

/// Default byte cap for [`EvolveBakeCache`] (32 MiB).
pub const DEFAULT_EVOLVE_CACHE_MAX_BYTES: usize = 32 * 1024 * 1024;

const CACHE_SCHEMA_VERSION: &[u8] = b"animatix-evolve-cache-v1";

/// Cached output of baking a single `evolve` block.
#[derive(Debug, Clone)]
pub(crate) struct CachedBlockOutput {
    pub baked_pub_series: Vec<(String, BakedSeries)>,
    pub transient_step_series: Vec<(String, BakedSeries)>,
    pub steps_executed: usize,
    pub pub_memory_bytes: usize,
}

#[derive(Debug)]
struct CacheEntry {
    output: CachedBlockOutput,
    cached_bytes: usize,
    last_used: u64,
}

#[derive(Debug, Default)]
struct CacheInner {
    entries: HashMap<u128, CacheEntry>,
    total_bytes: usize,
    access_clock: u64,
    hits: u64,
    misses: u64,
}

/// Thread-safe, byte-bounded LRU cache of baked `evolve` block outputs keyed by
/// deterministic 128-bit content hash.
///
/// Pass via [`crate::timeline::BuildOptions::with_evolve_bake_cache`] across
/// rebuilds (e.g. GUI hot-reload) to skip lowering and integration for
/// unchanged simulation blocks.
#[derive(Debug)]
pub struct EvolveBakeCache {
    max_bytes: usize,
    inner: Mutex<CacheInner>,
}

impl Default for EvolveBakeCache {
    fn default() -> Self {
        Self::new(DEFAULT_EVOLVE_CACHE_MAX_BYTES)
    }
}

impl EvolveBakeCache {
    /// Create a new cache bounded to `max_bytes` of backing sample buffers.
    pub fn new(max_bytes: usize) -> Self {
        Self {
            max_bytes,
            inner: Mutex::new(CacheInner::default()),
        }
    }

    /// Configured byte budget for cached sample buffers.
    pub fn max_bytes(&self) -> usize {
        self.max_bytes
    }

    /// Total backing sample buffer bytes currently stored in the cache.
    pub fn total_bytes(&self) -> usize {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).total_bytes
    }

    /// Number of cached block entries currently retained.
    pub fn len(&self) -> usize {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).entries.len()
    }

    /// Whether the cache currently holds zero entries.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Cumulative number of cache hits observed by this instance.
    pub fn hits(&self) -> u64 {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).hits
    }

    /// Cumulative number of cache misses observed by this instance.
    pub fn misses(&self) -> u64 {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).misses
    }

    /// Drop all cached entries and reset byte usage (preserving hit/miss counters).
    pub fn clear(&self) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.entries.clear();
        inner.total_bytes = 0;
    }

    /// Look up a cached block output by content hash, updating LRU recency.
    pub(crate) fn get(&self, key: u128) -> Option<CachedBlockOutput> {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.access_clock = inner.access_clock.wrapping_add(1);
        let clock = inner.access_clock;
        if let Some(entry) = inner.entries.get_mut(&key) {
            entry.last_used = clock;
            let cloned = entry.output.clone();
            inner.hits += 1;
            Some(cloned)
        } else {
            inner.misses += 1;
            None
        }
    }

    /// Insert a baked block output, evicting least-recently-used entries until
    /// `total_bytes <= max_bytes`. Entries larger than `max_bytes` are skipped.
    pub(crate) fn insert(&self, key: u128, output: CachedBlockOutput) {
        let transient_bytes: usize =
            output.transient_step_series.iter().map(|(_, s)| s.memory_bytes()).sum();
        let cached_bytes = output.pub_memory_bytes.saturating_add(transient_bytes);
        if self.max_bytes == 0 || cached_bytes > self.max_bytes {
            return;
        }

        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(prev) = inner.entries.remove(&key) {
            inner.total_bytes = inner.total_bytes.saturating_sub(prev.cached_bytes);
        }

        while inner.total_bytes.saturating_add(cached_bytes) > self.max_bytes
            && !inner.entries.is_empty()
        {
            let Some((&lru_key, _)) = inner.entries.iter().min_by_key(|(_, e)| e.last_used) else {
                break;
            };
            if let Some(evicted) = inner.entries.remove(&lru_key) {
                inner.total_bytes = inner.total_bytes.saturating_sub(evicted.cached_bytes);
            }
        }

        inner.access_clock = inner.access_clock.wrapping_add(1);
        let last_used = inner.access_clock;
        inner.total_bytes = inner.total_bytes.saturating_add(cached_bytes);
        inner.entries.insert(
            key,
            CacheEntry {
                output,
                cached_bytes,
                last_used,
            },
        );
    }
}

/// Compute a deterministic 128-bit content hash for `block`, or `None` if the
/// block references opaque/uncacheable values or an uncacheable upstream block.
pub(crate) fn compute_block_hash(
    block: &PendingEvolveBlock,
    fallback_end_s: f64,
    config: &EvolveBakeConfig,
    coupled_names: &HashSet<String>,
    upstream_hashes: &HashMap<String, Option<u128>>,
) -> Option<u128> {
    let mut h = Fnv1a128::with_domain(CACHE_SCHEMA_VERSION);

    // 1. Baking config parameters (captures BuildQuality differences too).
    h.tag(0x01);
    h.usize(config.per_block_step_cap);
    h.usize(config.scene_step_cap);
    h.usize(config.scene_memory_cap_bytes);
    h.f64(config.default_dt_s);
    h.f64(config.default_sample_rate_hz);

    // 2. Implicit timing anchors only when not overridden by explicit modifiers.
    h.tag(0x02);
    let has_explicit_from = block.modifiers.iter().any(|m| m.name.as_deref() == Some("from"));
    h.bool(has_explicit_from);
    if !has_explicit_from {
        h.u64(block.at_ms);
    }
    let has_explicit_end = block
        .modifiers
        .iter()
        .any(|m| matches!(m.name.as_deref(), Some("to") | Some("duration")));
    h.bool(has_explicit_end);
    if !has_explicit_end {
        h.f64(fallback_end_s);
    }

    // 3. Coupled outputs required at step-rate for downstream blocks.
    h.tag(0x03);
    let mut required_coupled = BTreeSet::new();
    for name in &block.pub_state_names {
        if coupled_names.contains(name) {
            required_coupled.insert(name.as_str());
        }
    }
    for stmt in &block.body {
        if let Stmt::StateDecl {
            is_pub: true, name, ..
        } = stmt
            && coupled_names.contains(name)
        {
            required_coupled.insert(name.as_str());
        }
    }
    h.usize(required_coupled.len());
    for name in required_coupled {
        h.str(name);
    }

    // 4. Normalized modifiers & body AST (spans and comments stripped).
    h.tag(0x04);
    h.usize(block.modifiers.len());
    for m in &block.modifiers {
        ast_hash::hash_modifier(&mut h, m);
    }

    h.tag(0x05);
    ast_hash::hash_stmts(&mut h, &block.body);

    h.tag(0x06);
    h.usize(block.pub_state_names.len());
    for name in &block.pub_state_names {
        h.str(name);
    }

    // 5. Free variable bindings, referenced user functions, and upstream Merkle hashes.
    let free_refs = collect_block_free_refs(block);
    h.tag(0x07);
    h.usize(free_refs.len());
    let mut visited_fns = HashSet::new();
    for name in free_refs {
        h.str(&name);
        if let Some(upstream_entry) = upstream_hashes.get(&name) {
            let upstream_hash = (*upstream_entry)?;
            h.tag(0xA1);
            h.u128(upstream_hash);
        } else if let Some(val) = block.initial_env.get_path(&name) {
            h.tag(0xA2);
            hash_value(&mut h, &val, &name, &block.initial_env, upstream_hashes, &mut visited_fns)?;
        } else {
            h.tag(0xA0);
        }
    }

    Some(h.finish())
}

fn collect_block_free_refs(block: &PendingEvolveBlock) -> BTreeSet<String> {
    let mut refs = BTreeSet::new();
    let mut declared_states = HashSet::new();

    for m in &block.modifiers {
        collect_expr_refs(&m.value, &declared_states, &mut refs);
    }

    let mut idx = 0;
    while idx < block.body.len() {
        match &block.body[idx] {
            Stmt::Comment(..) => idx += 1,
            Stmt::StateDecl { name, value, .. } => {
                collect_expr_refs(value, &declared_states, &mut refs);
                declared_states.insert(name.clone());
                idx += 1;
            },
            _ => break,
        }
    }

    for stmt in &block.body[idx..] {
        collect_stmt_refs(stmt, &declared_states, &mut refs);
    }

    refs.remove("t");
    refs.remove("elapsed");
    refs.remove("dt");
    refs
}

fn collect_stmt_refs(stmt: &Stmt, bound: &HashSet<String>, out: &mut BTreeSet<String>) {
    match stmt {
        Stmt::Comment(..) => {},
        Stmt::StateDecl { value, .. } | Stmt::LetDecl { value, .. } => {
            collect_expr_refs(value, bound, out);
        },
        Stmt::Assignment {
            target,
            value,
            modifiers,
            ..
        } => {
            for seg in target {
                if let TargetSegment::Indexed { index, .. } = seg {
                    collect_expr_refs(index, bound, out);
                }
            }
            collect_expr_refs(value, bound, out);
            for m in modifiers {
                collect_expr_refs(&m.value, bound, out);
            }
        },
        Stmt::Conditional {
            condition,
            then_branch,
            else_branch,
            ..
        } => {
            collect_expr_refs(condition, bound, out);
            for s in then_branch {
                collect_stmt_refs(s, bound, out);
            }
            if let Some(else_stmts) = else_branch {
                for s in else_stmts {
                    collect_stmt_refs(s, bound, out);
                }
            }
        },
        Stmt::Block { body, .. } => {
            for s in body {
                collect_stmt_refs(s, bound, out);
            }
        },
        Stmt::Return {
            value: Some(expr), ..
        } => {
            collect_expr_refs(expr, bound, out);
        },
        Stmt::Expr {
            expr, modifiers, ..
        } => {
            collect_expr_refs(expr, bound, out);
            for m in modifiers {
                collect_expr_refs(&m.value, bound, out);
            }
        },
        Stmt::Match {
            scrutinee, arms, ..
        } => {
            collect_expr_refs(scrutinee, bound, out);
            for (_, body) in arms {
                for s in body {
                    collect_stmt_refs(s, bound, out);
                }
            }
        },
        Stmt::ForLoop {
            iterable,
            body,
            modifiers,
            ..
        } => {
            collect_expr_refs(iterable, bound, out);
            for m in modifiers {
                collect_expr_refs(&m.value, bound, out);
            }
            for s in body {
                collect_stmt_refs(s, bound, out);
            }
        },
        Stmt::Integrate { body, .. } => {
            collect_integrate_refs(body, bound, out);
        },
        _ => {},
    }
}

fn collect_integrate_refs(
    stmts: &[crate::ast::IntegrateStmt],
    bound: &HashSet<String>,
    out: &mut BTreeSet<String>,
) {
    let mut local_bound = bound.clone();
    for stmt in stmts {
        match stmt {
            crate::ast::IntegrateStmt::LetDecl { name, value, .. } => {
                collect_expr_refs(value, &local_bound, out);
                local_bound.insert(name.clone());
            },
            crate::ast::IntegrateStmt::DerivAssign { value, .. } => {
                collect_expr_refs(value, &local_bound, out);
            },
            crate::ast::IntegrateStmt::Conditional {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                collect_expr_refs(condition, &local_bound, out);
                collect_integrate_refs(then_branch, &local_bound, out);
                if let Some(eb) = else_branch {
                    collect_integrate_refs(eb, &local_bound, out);
                }
            },
        }
    }
}

fn collect_expr_refs(expr: &Expr, bound: &HashSet<String>, out: &mut BTreeSet<String>) {
    animatix_syntax::walk::walk_expr(expr, &mut |e| match e {
        Expr::Ident(n) => {
            if !bound.contains(n) {
                out.insert(n.clone());
            }
        },
        Expr::Path(parts) if !parts.is_empty() => {
            if !bound.contains(&parts[0]) {
                out.insert(parts[0].clone());
                if parts.len() > 1 {
                    out.insert(parts.join("."));
                }
            }
        },
        Expr::QualifiedPath(parts) if !parts.is_empty() => {
            out.insert(parts.join("::"));
        },
        _ => {},
    });
}

fn hash_value(
    h: &mut Fnv1a128,
    val: &Value,
    lookup_name: &str,
    env: &Environment,
    upstream_hashes: &HashMap<String, Option<u128>>,
    visited_fns: &mut HashSet<String>,
) -> Option<()> {
    match val {
        Value::Null => h.tag(0x00),
        Value::Unit => h.tag(0x01),
        Value::Bool(b) => {
            h.tag(0x02);
            h.bool(*b);
        },
        Value::Num(n) => {
            h.tag(0x03);
            h.f64(*n);
        },
        Value::Duration(d) => {
            h.tag(0x04);
            h.f64(*d);
        },
        Value::Str(s) => {
            h.tag(0x05);
            h.str(s);
        },
        Value::Vec2(v) => {
            h.tag(0x06);
            h.f64(v[0]);
            h.f64(v[1]);
        },
        Value::Vec3(v) => {
            h.tag(0x07);
            h.f64(v[0]);
            h.f64(v[1]);
            h.f64(v[2]);
        },
        Value::Vec4(v) => {
            h.tag(0x08);
            for x in v {
                h.f64(*x);
            }
        },
        Value::Color(c) => {
            h.tag(0x09);
            for x in c {
                h.f64(*x);
            }
        },
        Value::List(items) => {
            h.tag(0x0A);
            h.usize(items.len());
            for item in items.iter() {
                hash_value(h, item, "", env, upstream_hashes, visited_fns)?;
            }
        },
        Value::Object(ty, map) => {
            h.tag(0x0B);
            h.str(ty);
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            h.usize(keys.len());
            for k in keys {
                h.str(k);
                hash_value(h, &map[k], k, env, upstream_hashes, visited_fns)?;
            }
        },
        Value::Easing(easing) => {
            h.tag(0x0C);
            ast_hash::hash_easing(h, easing);
        },
        Value::RegisteredFn { name, .. } => {
            h.tag(0x0D);
            h.str(name);
        },
        Value::NativeFn(_) => {
            if !lookup_name.is_empty()
                && crate::timeline::builtins::is_standard_callable(lookup_name, env)
            {
                h.tag(0x0E);
                h.str(lookup_name);
            } else {
                return None;
            }
        },
        Value::UserFn {
            name,
            params,
            return_type,
            body,
            component_scope,
            ..
        } => {
            if component_scope.is_some() {
                return None;
            }
            h.tag(0x0F);
            h.str(name);
            if visited_fns.insert(name.clone()) {
                h.usize(params.len());
                let mut bound = HashSet::new();
                for p in params.iter() {
                    ast_hash::hash_param_def(h, p);
                    bound.insert(p.name.clone());
                }
                ast_hash::hash_opt_type_annotation(h, return_type.as_ref());
                ast_hash::hash_stmts(h, body);

                let mut fn_refs = BTreeSet::new();
                for p in params.iter() {
                    if let Some(default_expr) = &p.default {
                        collect_expr_refs(default_expr, &bound, &mut fn_refs);
                    }
                }
                for stmt in body.iter() {
                    collect_stmt_refs(stmt, &bound, &mut fn_refs);
                }
                h.usize(fn_refs.len());
                for dep in fn_refs {
                    h.str(&dep);
                    if let Some(upstream_entry) = upstream_hashes.get(&dep) {
                        let upstream_hash = (*upstream_entry)?;
                        h.tag(0xB2);
                        h.u128(upstream_hash);
                    } else if let Some(dep_val) = env.get_path(&dep) {
                        h.tag(0xB1);
                        hash_value(h, &dep_val, &dep, env, upstream_hashes, visited_fns)?;
                    } else {
                        h.tag(0xB0);
                    }
                }
            }
        },
        Value::Closure(..)
        | Value::ActorRef(_)
        | Value::TimelinePlan(_)
        | Value::FluentResources(_)
        | Value::PropRef { .. } => return None,
    }
    Some(())
}
