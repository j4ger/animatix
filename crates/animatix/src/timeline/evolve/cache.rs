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

use crate::ast::{
    AssignOp, BinaryOp, CallArgument, Expr, MatchPattern, Modifier, ParamDef, Property, Stmt,
    TargetSegment, TypeAnnotation, UnaryOp,
};
use crate::timeline::Timeline;
use crate::timeline::env::{Environment, Value};

use super::series::BakedSeries;
use super::{EvolveBakeConfig, PendingEvolveBlock};

/// Default byte cap for [`EvolveBakeCache`] (32 MiB).
pub const DEFAULT_EVOLVE_CACHE_MAX_BYTES: usize = 32 * 1024 * 1024;

const FNV_OFFSET_BASIS_128: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
const FNV_PRIME_128: u128 = 0x0000_0000_0100_0000_0000_0000_0000_013b;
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

/// Deterministic 128-bit FNV-1a hasher with explicit framing helpers.
struct ContentHasher {
    state: u128,
}

impl ContentHasher {
    fn new() -> Self {
        let mut h = Self {
            state: FNV_OFFSET_BASIS_128,
        };
        h.bytes(CACHE_SCHEMA_VERSION);
        h
    }

    #[inline]
    fn write_raw(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.state ^= b as u128;
            self.state = self.state.wrapping_mul(FNV_PRIME_128);
        }
    }

    #[inline]
    fn tag(&mut self, tag: u8) {
        self.write_raw(&[tag]);
    }

    #[inline]
    fn bool(&mut self, v: bool) {
        self.tag(u8::from(v));
    }

    #[inline]
    fn u64(&mut self, v: u64) {
        self.write_raw(&v.to_le_bytes());
    }

    #[inline]
    fn u128(&mut self, v: u128) {
        self.write_raw(&v.to_le_bytes());
    }

    #[inline]
    fn usize(&mut self, v: usize) {
        self.u64(v as u64);
    }

    #[inline]
    fn f64(&mut self, v: f64) {
        self.u64(v.to_bits());
    }

    #[inline]
    fn bytes(&mut self, data: &[u8]) {
        self.usize(data.len());
        self.write_raw(data);
    }

    #[inline]
    fn str(&mut self, s: &str) {
        self.bytes(s.as_bytes());
    }

    #[inline]
    fn finish(self) -> u128 {
        self.state
    }
}

/// Compute a deterministic 128-bit content hash for `block`, or `None` if the
/// block references opaque/uncacheable values or an uncacheable upstream block.
pub(crate) fn compute_block_hash(
    block: &PendingEvolveBlock,
    timeline: &Timeline,
    config: &EvolveBakeConfig,
    coupled_names: &HashSet<String>,
    upstream_hashes: &HashMap<String, Option<u128>>,
) -> Option<u128> {
    let mut h = ContentHasher::new();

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
        .any(|m| matches!(m.name.as_deref(), Some("to") | Some("duration") | None));
    h.bool(has_explicit_end);
    if !has_explicit_end {
        h.f64(timeline.playback_duration_seconds());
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
        hash_modifier(&mut h, m)?;
    }

    h.tag(0x05);
    hash_stmts(&mut h, &block.body)?;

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
            hash_value(&mut h, &val, &name, &block.initial_env, &mut visited_fns)?;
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
        _ => {},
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
    h: &mut ContentHasher,
    val: &Value,
    lookup_name: &str,
    env: &Environment,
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
                hash_value(h, item, "", env, visited_fns)?;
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
                hash_value(h, &map[k], k, env, visited_fns)?;
            }
        },
        Value::Easing(easing) => {
            h.tag(0x0C);
            h.str(&format!("{easing:?}"));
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
                    hash_param_def(h, p)?;
                    bound.insert(p.name.clone());
                }
                hash_opt_type_annotation(h, return_type.as_ref());
                hash_stmts(h, body)?;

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
                    if let Some(dep_val) = env.get_path(&dep) {
                        h.tag(0xB1);
                        hash_value(h, &dep_val, &dep, env, visited_fns)?;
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

fn hash_modifier(h: &mut ContentHasher, m: &Modifier) -> Option<()> {
    match &m.name {
        Some(n) => {
            h.tag(1);
            h.str(n);
        },
        None => h.tag(0),
    }
    hash_expr(h, &m.value)
}

fn hash_param_def(h: &mut ContentHasher, p: &ParamDef) -> Option<()> {
    h.str(&p.name);
    hash_opt_type_annotation(h, p.param_type.as_ref());
    match &p.default {
        Some(expr) => {
            h.tag(1);
            hash_expr(h, expr)?;
        },
        None => h.tag(0),
    }
    Some(())
}

fn hash_opt_type_annotation(h: &mut ContentHasher, ty: Option<&TypeAnnotation>) {
    match ty {
        Some(t) => {
            h.tag(1);
            h.str(&format!("{t:?}"));
        },
        None => h.tag(0),
    }
}

fn hash_stmts(h: &mut ContentHasher, stmts: &[Stmt]) -> Option<()> {
    let non_comment_count = stmts.iter().filter(|s| !matches!(s, Stmt::Comment(..))).count();
    h.usize(non_comment_count);
    for stmt in stmts {
        if !matches!(stmt, Stmt::Comment(..)) {
            hash_stmt(h, stmt)?;
        }
    }
    Some(())
}

fn hash_stmt(h: &mut ContentHasher, stmt: &Stmt) -> Option<()> {
    match stmt {
        Stmt::Comment(..) => {},
        Stmt::StateDecl {
            is_pub,
            name,
            value,
            ..
        } => {
            h.tag(0x10);
            h.bool(*is_pub);
            h.str(name);
            hash_expr(h, value)?;
        },
        Stmt::LetDecl {
            is_pub,
            name,
            value,
            ..
        } => {
            h.tag(0x11);
            h.bool(*is_pub);
            h.str(name);
            hash_expr(h, value)?;
        },
        Stmt::Assignment {
            target,
            property,
            op,
            value,
            modifiers,
            easing,
            ..
        } => {
            h.tag(0x12);
            h.usize(target.len());
            for seg in target {
                hash_target_segment(h, seg)?;
            }
            h.str(property);
            h.tag(match op {
                AssignOp::Set => 0,
                AssignOp::AddAssign => 1,
                AssignOp::SubAssign => 2,
                AssignOp::MulAssign => 3,
            });
            hash_expr(h, value)?;
            h.usize(modifiers.len());
            for m in modifiers {
                hash_modifier(h, m)?;
            }
            match easing {
                Some(e) => {
                    h.tag(1);
                    h.str(&format!("{e:?}"));
                },
                None => h.tag(0),
            }
        },
        Stmt::Conditional {
            condition,
            then_branch,
            else_branch,
            ..
        } => {
            h.tag(0x13);
            hash_expr(h, condition)?;
            hash_stmts(h, then_branch)?;
            match else_branch {
                Some(stmts) => {
                    h.tag(1);
                    hash_stmts(h, stmts)?;
                },
                None => h.tag(0),
            }
        },
        Stmt::Block { body, .. } => {
            h.tag(0x14);
            hash_stmts(h, body)?;
        },
        Stmt::Return { value, .. } => {
            h.tag(0x15);
            match value {
                Some(expr) => {
                    h.tag(1);
                    hash_expr(h, expr)?;
                },
                None => h.tag(0),
            }
        },
        Stmt::Expr {
            expr, modifiers, ..
        } => {
            h.tag(0x16);
            hash_expr(h, expr)?;
            h.usize(modifiers.len());
            for m in modifiers {
                hash_modifier(h, m)?;
            }
        },
        Stmt::Match {
            scrutinee, arms, ..
        } => {
            h.tag(0x17);
            hash_expr(h, scrutinee)?;
            h.usize(arms.len());
            for (pat, body) in arms {
                hash_match_pattern(h, pat);
                hash_stmts(h, body)?;
            }
        },
        Stmt::ForLoop {
            var,
            iterable,
            modifiers,
            body,
            ..
        } => {
            h.tag(0x18);
            h.str(&format!("{var:?}"));
            hash_expr(h, iterable)?;
            h.usize(modifiers.len());
            for m in modifiers {
                hash_modifier(h, m)?;
            }
            hash_stmts(h, body)?;
        },
        _ => return None,
    }
    Some(())
}

fn hash_target_segment(h: &mut ContentHasher, seg: &TargetSegment) -> Option<()> {
    match seg {
        TargetSegment::Static(s) => {
            h.tag(0);
            h.str(s);
        },
        TargetSegment::Indexed { base, index } => {
            h.tag(1);
            h.str(base);
            hash_expr(h, index)?;
        },
        TargetSegment::Wildcard { base } => {
            h.tag(2);
            h.str(base);
        },
        _ => return None,
    }
    Some(())
}

fn hash_match_pattern(h: &mut ContentHasher, pat: &MatchPattern) {
    match pat {
        MatchPattern::Wildcard => h.tag(0),
        MatchPattern::Num(n) => {
            h.tag(1);
            h.f64(*n);
        },
        MatchPattern::Str(s) => {
            h.tag(2);
            h.str(s);
        },
        MatchPattern::Bool(b) => {
            h.tag(3);
            h.bool(*b);
        },
        MatchPattern::Range(a, b) => {
            h.tag(4);
            hash_match_pattern(h, a);
            hash_match_pattern(h, b);
        },
        MatchPattern::Or(pats) => {
            h.tag(5);
            h.usize(pats.len());
            for p in pats {
                hash_match_pattern(h, p);
            }
        },
        MatchPattern::Tuple(pats) => {
            h.tag(6);
            h.usize(pats.len());
            for p in pats {
                hash_match_pattern(h, p);
            }
        },
    }
}

fn hash_expr(h: &mut ContentHasher, expr: &Expr) -> Option<()> {
    match expr {
        Expr::Num(n) => {
            h.tag(0x20);
            h.f64(*n);
        },
        Expr::Percent(n) => {
            h.tag(0x21);
            h.f64(*n);
        },
        Expr::Duration(n) => {
            h.tag(0x22);
            h.f64(*n);
        },
        Expr::Str(s) => {
            h.tag(0x23);
            h.str(s);
        },
        Expr::Bool(b) => {
            h.tag(0x24);
            h.bool(*b);
        },
        Expr::Null => h.tag(0x25),
        Expr::Unit => h.tag(0x26),
        Expr::Color(rgba) => {
            h.tag(0x27);
            h.write_raw(rgba);
        },
        Expr::Ident(s) => {
            h.tag(0x28);
            h.str(s);
        },
        Expr::Path(parts) => {
            h.tag(0x29);
            h.usize(parts.len());
            for p in parts {
                h.str(p);
            }
        },
        Expr::QualifiedPath(parts) => {
            h.tag(0x2A);
            h.usize(parts.len());
            for p in parts {
                h.str(p);
            }
        },
        Expr::Field(recv, field) => {
            h.tag(0x2B);
            hash_expr(h, recv)?;
            h.str(field);
        },
        Expr::Index(recv, idx) => {
            h.tag(0x2C);
            hash_expr(h, recv)?;
            hash_expr(h, idx)?;
        },
        Expr::Tuple(items) => {
            h.tag(0x2D);
            h.usize(items.len());
            for item in items {
                hash_expr(h, item)?;
            }
        },
        Expr::List(items) => {
            h.tag(0x2E);
            h.usize(items.len());
            for item in items {
                hash_expr(h, item)?;
            }
        },
        Expr::Binary(l, op, r) => {
            h.tag(0x2F);
            hash_binary_op(h, op);
            hash_expr(h, l)?;
            hash_expr(h, r)?;
        },
        Expr::Unary(op, inner) => {
            h.tag(0x30);
            hash_unary_op(h, op);
            hash_expr(h, inner)?;
        },
        Expr::Call(callee, args) => {
            h.tag(0x31);
            hash_expr(h, callee)?;
            h.usize(args.len());
            for CallArgument { name, value, .. } in args {
                match name {
                    Some(n) => {
                        h.tag(1);
                        h.str(n);
                    },
                    None => h.tag(0),
                }
                hash_expr(h, value)?;
            }
        },
        Expr::Closure(params, body) => {
            h.tag(0x32);
            h.usize(params.len());
            for p in params {
                h.str(p);
            }
            hash_expr(h, body)?;
        },
        Expr::LetChain(bindings, tail) => {
            h.tag(0x33);
            h.usize(bindings.len());
            for (name, val) in bindings {
                h.str(name);
                hash_expr(h, val)?;
            }
            hash_expr(h, tail)?;
        },
        Expr::Conditional(c, t, e) => {
            h.tag(0x34);
            hash_expr(h, c)?;
            hash_expr(h, t)?;
            hash_expr(h, e)?;
        },
        Expr::Match(scrutinee, arms) => {
            h.tag(0x35);
            hash_expr(h, scrutinee)?;
            h.usize(arms.len());
            for (pat, body) in arms {
                hash_match_pattern(h, pat);
                hash_expr(h, body)?;
            }
        },
        Expr::Construct(ty, props) => {
            h.tag(0x36);
            h.str(ty);
            h.usize(props.len());
            for Property { name, value, .. } in props {
                h.str(name);
                hash_expr(h, value)?;
            }
        },
        Expr::Timeline(_) | Expr::Sequence(_) | Expr::Stagger { .. } => return None,
    }
    Some(())
}

fn hash_binary_op(h: &mut ContentHasher, op: &BinaryOp) {
    h.str(&format!("{op:?}"));
}

fn hash_unary_op(h: &mut ContentHasher, op: &UnaryOp) {
    h.str(&format!("{op:?}"));
}
