use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use super::fold::Folder;
use super::{
    FastIndex, FastSlotSource, Index, IndexPath, LoopBody, PreparedAssign, PreparedFastAssign,
    PreparedFastExpr, PreparedFastIndexed, PreparedModifiers, Statement, StaticTarget, Target,
};
use crate::ast::LoopPattern;
use crate::timeline::modifier_runtime::ir::fast_program::{
    FastValueExpr, unqualified_builtin_names,
};
use crate::timeline::modifier_runtime::ir::fast_scalar::{
    FastScalarExpr, FastSlotKey, compile_fast_scalar_slots, compile_fast_vec2_slots,
    compile_fast_vec3_slots, mark_numeric_slots,
};
use crate::timeline::modifier_runtime::ir::overrides::resolve_property_id;
use crate::timeline::modifier_runtime::ir::{CompiledExpr, ModifierIrProgram, ModifierIrStmt};
use crate::timeline::{Timeline, Value};

const MAX_FIXED_ITERATIONS: usize = 64;
const MAX_PLANNED_STATEMENTS: usize = 4096;
const MAX_DENSE_INDEX_LEN: usize = 4096;

pub(crate) fn prepare(
    timeline: &Timeline,
    source: Arc<ModifierIrProgram>,
) -> Option<Arc<PreparedModifiers>> {
    if source.statements.is_empty() {
        return None;
    }
    let _stage = crate::perf::ScopedStage::new(crate::perf::stage::MODIFIER_PREPARE);
    let mut shadowed = (*timeline.frame_written_vars).clone();
    collect_names(&source.statements, &mut shadowed);
    let mut planner = Planner {
        timeline,
        folder: Folder::new(timeline, shadowed.clone()),
        paths: HashMap::new(),
        remaining: MAX_PLANNED_STATEMENTS,
        shadowed: &shadowed,
        actor_roots: BTreeSet::new(),
    };
    let mut statements = planner.statements(&source.statements, &mut HashMap::new())?;
    let actor_roots: Vec<String> = planner.actor_roots.into_iter().collect();
    let guards: Vec<(String, Value)> = planner.folder.guards.into_iter().collect();
    let locals = super::slots::compile(timeline, &mut statements, &shadowed).unwrap_or_default();
    let mut fast_builtins = BTreeSet::new();
    promote_fast_assigns(timeline, &shadowed, &mut statements, &mut fast_builtins);
    Some(Arc::new(PreparedModifiers {
        source,
        env_base: Arc::clone(&timeline.env_base),
        guards,
        actor_roots,
        fast_builtins: fast_builtins.into_iter().collect(),
        statements,
        locals,
    }))
}

fn promote_fast_assigns(
    timeline: &Timeline,
    written: &HashSet<String>,
    statements: &mut [Statement],
    fast_builtins: &mut BTreeSet<String>,
) {
    for stmt in statements {
        match stmt {
            Statement::StoreLocal(index, value) => {
                if let Some(fast) =
                    compile_prepared_fast_expr(timeline, written, value, false, fast_builtins)
                {
                    *stmt = Statement::FastStoreLocal(*index, Box::new(fast));
                }
            },
            Statement::Assign(assign) => {
                if let Some(fast) = compile_prepared_fast_expr(
                    timeline,
                    written,
                    &assign.value,
                    false,
                    fast_builtins,
                ) {
                    *stmt = Statement::FastAssign(Box::new(PreparedFastAssign {
                        target: StaticTarget {
                            entity: assign.target.entity,
                            label: assign.target.label.clone(),
                            root: assign.target.root.clone(),
                            authored_target_key: assign.target.authored_target_key.clone(),
                            authored_property: assign.target.authored_property.clone(),
                            prop_id: assign.target.prop_id,
                            property: assign.target.property.clone(),
                            env_key: assign.target.env_key.clone(),
                            may_be_object: assign.target.may_be_object,
                            mirror_to_env: assign.target.mirror_to_env,
                        },
                        fast,
                    }));
                }
            },
            Statement::Indexed {
                base,
                property,
                prop_id,
                value,
                index,
            } => {
                if let Some(fast_value) =
                    compile_prepared_fast_expr(timeline, written, value, false, fast_builtins)
                {
                    let fast_index = match index {
                        Index::Bound(target) => FastIndex::Bound(Arc::clone(target)),
                        Index::Fixed(idx) => FastIndex::Fixed(*idx),
                        Index::Dynamic(expr) => {
                            if let Some(fast_idx) = compile_prepared_fast_expr(
                                timeline,
                                written,
                                expr,
                                true,
                                fast_builtins,
                            ) && matches!(fast_idx.expr, FastValueExpr::Scalar(_))
                            {
                                FastIndex::FastDynamic(fast_idx)
                            } else {
                                FastIndex::Dynamic(expr.clone())
                            }
                        },
                    };
                    *stmt = Statement::FastIndexed(Box::new(PreparedFastIndexed {
                        base: Arc::clone(base),
                        property: property.clone(),
                        prop_id: *prop_id,
                        fast_value,
                        index: fast_index,
                    }));
                }
            },
            Statement::Unrolled(bodies) => {
                for body in bodies {
                    promote_fast_assigns(timeline, written, body, fast_builtins);
                }
            },
            Statement::Branch { yes, no, .. } => {
                promote_fast_assigns(timeline, written, yes, fast_builtins);
                promote_fast_assigns(timeline, written, no, fast_builtins);
            },
            Statement::Loop { body, .. } => match body {
                LoopBody::Fixed(bodies) => {
                    for body in bodies {
                        promote_fast_assigns(timeline, written, body, fast_builtins);
                    }
                },
                LoopBody::Dynamic(body) => {
                    promote_fast_assigns(timeline, written, body, fast_builtins);
                },
            },
            Statement::Generic(_)
            | Statement::FastStoreLocal(..)
            | Statement::FastAssign(_)
            | Statement::FastIndexed(_) => {},
        }
    }
}

fn compile_prepared_fast_expr(
    timeline: &Timeline,
    written: &HashSet<String>,
    value: &CompiledExpr,
    allow_bare_slot: bool,
    fast_builtins: &mut BTreeSet<String>,
) -> Option<PreparedFastExpr> {
    if !allow_bare_slot
        && matches!(value, CompiledExpr::LoadEnv(_) | CompiledExpr::ModifierLocal(..))
    {
        return None;
    }

    let mut slot_keys = Vec::new();
    let (expr, builtin_names) = if let Some((x, y)) =
        compile_fast_vec2_slots(value, "\0", &mut slot_keys)
    {
        (FastValueExpr::Vec2(x, y), unqualified_builtin_names(value))
    } else if let Some((x, y, z)) = compile_fast_vec3_slots(value, "\0", &mut slot_keys) {
        (FastValueExpr::Vec3(Box::new([x, y, z])), unqualified_builtin_names(value))
    } else if let CompiledExpr::Const(Value::Vec2([x, y])) = value {
        (
            FastValueExpr::Vec2(FastScalarExpr::Const(*x), FastScalarExpr::Const(*y)),
            Vec::new(),
        )
    } else if let CompiledExpr::Const(Value::Vec3([x, y, z])) = value {
        (
            FastValueExpr::Vec3(Box::new([
                FastScalarExpr::Const(*x),
                FastScalarExpr::Const(*y),
                FastScalarExpr::Const(*z),
            ])),
            Vec::new(),
        )
    } else {
        let s = compile_fast_scalar_slots(value, "\0", &mut slot_keys)?;
        let expr = if crate::timeline::modifier_runtime::ir::fast_scalar::boolean_result(value) {
            FastValueExpr::Bool(s)
        } else {
            FastValueExpr::Scalar(s)
        };
        (expr, unqualified_builtin_names(value))
    };

    let all_standard_in_base = builtin_names.iter().all(|name| {
        !written.contains(name)
            && crate::timeline::builtins::is_standard_binding(name, timeline.env_base.get(name))
    });
    if all_standard_in_base {
        for name in &builtin_names {
            fast_builtins.insert(name.clone());
        }
    }

    let mut numeric_slots = vec![false; slot_keys.len()];
    match &expr {
        FastValueExpr::Scalar(s) => mark_numeric_slots(s, false, &mut numeric_slots),
        FastValueExpr::Bool(s) => mark_numeric_slots(s, true, &mut numeric_slots),
        FastValueExpr::Vec2(x, y) => {
            mark_numeric_slots(x, false, &mut numeric_slots);
            mark_numeric_slots(y, false, &mut numeric_slots);
        },
        FastValueExpr::Vec3(axes) => {
            for axis in axes.as_ref() {
                mark_numeric_slots(axis, false, &mut numeric_slots);
            }
        },
    }

    let slots = slot_keys
        .into_iter()
        .enumerate()
        .map(|(i, key)| {
            let truthy_only = !numeric_slots[i];
            match key {
                FastSlotKey::Env(name) => FastSlotSource::Env {
                    name: name.to_owned(),
                    truthy_only,
                },
                FastSlotKey::Local(idx, name) => FastSlotSource::Local {
                    index: idx,
                    name: name.to_owned(),
                    truthy_only,
                },
            }
        })
        .collect();

    Some(PreparedFastExpr {
        expr,
        slots,
        builtin_names,
        verify_builtins_per_stmt: !all_standard_in_base,
        fallback_value: value.clone(),
    })
}

impl StaticTarget {
    fn resolve(
        timeline: &Timeline,
        target: &[String],
        target_key: &str,
        property: &str,
        written: &HashSet<String>,
    ) -> Self {
        let world = &timeline.world;
        let root = target
            .first()
            .cloned()
            .unwrap_or_else(|| target_key.split('.').next().unwrap_or(target_key).to_owned());
        let (entity, label, effective_property) = if !target_key.contains('.') {
            (world.get_id(target_key), target_key.to_owned(), property.to_owned())
        } else if let Some(id) = world.get_id(target_key) {
            (Some(id), target_key.to_owned(), property.to_owned())
        } else {
            let segments: smallvec::SmallVec<[&str; 4]> = target_key.split('.').collect();
            if let Some(resolved) = world.resolve_path(&segments) {
                (world.get_id(&resolved), resolved, property.to_owned())
            } else if segments.len() >= 2 && segments.last() == Some(&"view") {
                let prefix = &segments[..segments.len() - 1];
                let space_label = (prefix.len() == 1 && world.get_id(prefix[0]).is_some())
                    .then(|| prefix[0].to_string())
                    .or_else(|| world.resolve_path(prefix));
                if let Some(space_label) = space_label
                    && let Some(id) = world.get_id(&space_label)
                    && world.actor_type(id) == "Space3D"
                {
                    (Some(id), space_label, format!("view.{property}"))
                } else {
                    (None, target_key.to_owned(), property.to_owned())
                }
            } else {
                (None, target_key.to_owned(), property.to_owned())
            }
        };

        let prop_id = resolve_property_id(&effective_property);
        let mut env_key = String::new();
        crate::timeline::env_keys::property_into(&label, &effective_property, &mut env_key);
        let may_be_object = written.contains(&root)
            || timeline.variable_tracks.contains_key(&root)
            || matches!(
                timeline.env_base.get(&root),
                Some(v) if !matches!(v, Value::ActorRef(_))
            )
            || timeline.env.has_object_host_global(&root)
            || (entity.is_none() && root != "camera" && root != "scene");

        let mirror_to_env =
            may_be_object || timeline.needs_env_override(&label, &effective_property);
        Self {
            entity,
            label,
            root,
            authored_target_key: target_key.to_owned(),
            authored_property: property.to_owned(),
            prop_id,
            property: effective_property,
            env_key,
            may_be_object,
            mirror_to_env,
        }
    }
}

fn pattern_names(pattern: &LoopPattern) -> &[String] {
    match pattern {
        LoopPattern::Single(name) => std::slice::from_ref(name),
        LoopPattern::Tuple(names) => names,
    }
}

fn collect_names(stmts: &[ModifierIrStmt], names: &mut HashSet<String>) {
    for stmt in stmts {
        match stmt {
            ModifierIrStmt::Let { name, .. } => {
                names.insert(name.clone());
            },
            ModifierIrStmt::For {
                var,
                index_var,
                body,
                ..
            } => {
                names.extend(pattern_names(var).iter().cloned());
                names.extend(index_var.iter().cloned());
                collect_names(body, names);
            },
            ModifierIrStmt::If {
                then_branch,
                else_branch,
                ..
            } => {
                collect_names(then_branch, names);
                collect_names(else_branch, names);
            },
            _ => {}, // Actor property writes do not rebind bare scalar names.
        }
    }
}

struct Planner<'a> {
    timeline: &'a Timeline,
    folder: Folder<'a>,
    paths: HashMap<(String, usize, String), Arc<IndexPath>>,
    remaining: usize,
    shadowed: &'a HashSet<String>,
    actor_roots: BTreeSet<String>,
}

impl Planner<'_> {
    fn statements(
        &mut self,
        statements: &[ModifierIrStmt],
        locals: &mut HashMap<String, Value>,
    ) -> Option<Vec<Statement>> {
        self.remaining = self.remaining.checked_sub(statements.len())?;
        statements.iter().map(|stmt| self.statement(stmt, locals)).collect()
    }

    fn statement(
        &mut self,
        stmt: &ModifierIrStmt,
        locals: &mut HashMap<String, Value>,
    ) -> Option<Statement> {
        let prepared = match stmt {
            ModifierIrStmt::Let { name, value } => {
                let value = self.folder.expression(value, locals);
                if let CompiledExpr::Const(value) = &value {
                    locals.insert(name.clone(), value.clone());
                } else {
                    locals.remove(name);
                }
                Statement::Generic(ModifierIrStmt::Let {
                    name: name.clone(),
                    value,
                })
            },
            ModifierIrStmt::Assign {
                target,
                target_key,
                property,
                value,
            } => {
                // Dotted object writes can also change a binding reached by a subsequent read.
                let value = self.folder.expression(value, locals);
                if target_key.contains('.') {
                    locals.clear();
                }
                let resolved_target = StaticTarget::resolve(
                    self.timeline,
                    target,
                    target_key,
                    property,
                    self.shadowed,
                );
                if !resolved_target.may_be_object {
                    self.actor_roots.insert(resolved_target.root.clone());
                }
                Statement::Assign(Box::new(PreparedAssign {
                    target: resolved_target,
                    value,
                }))
            },
            ModifierIrStmt::If {
                condition,
                then_branch,
                else_branch,
            } => {
                let condition = self.folder.expression(condition, locals);
                let yes = self.statements(then_branch, &mut locals.clone())?;
                let no = self.statements(else_branch, &mut locals.clone())?;
                // An unknown branch may write any live local. Retain only values
                // established by subsequent straight-line bindings.
                locals.clear();
                Statement::Branch { condition, yes, no }
            },
            ModifierIrStmt::For {
                var,
                index_var,
                iterable,
                body,
            } => {
                let items = self.folder.expression(iterable, locals);
                let body = self.loop_body(var, index_var.as_deref(), &items, body, locals)?;
                locals.clear();
                Statement::Loop {
                    pattern: var.clone(),
                    index_var: index_var.clone(),
                    items,
                    body,
                }
            },
            ModifierIrStmt::AssignIndexed {
                base,
                index_position,
                index,
                property,
                value,
            } => {
                let value = self.folder.expression(value, locals);
                let mut effective_property = property.clone();
                let mut bound_base = self.path(base, *index_position, property);
                if bound_base.is_empty()
                    && let Some(space_base) = base.strip_suffix(".view")
                    && space_base.split('.').count() > *index_position
                {
                    let sub_prop = format!("view.{property}");
                    let candidate = self.path(space_base, *index_position, &sub_prop);
                    if !candidate.is_empty()
                        && candidate.all_targets(|target| {
                            self.timeline.world.actor_type(target.entity) == "Space3D"
                        })
                    {
                        bound_base = candidate;
                        effective_property = sub_prop;
                    }
                }
                let index = match self.folder.expression(index, locals) {
                    CompiledExpr::Const(Value::Num(n))
                        if n.is_finite() && n >= 0.0 && n == n.floor() =>
                    {
                        let index = n as usize;
                        bound_base
                            .get(index)
                            .map_or(Index::Fixed(index), |target| Index::Bound(Arc::clone(target)))
                    },
                    expression => Index::Dynamic(expression),
                };
                let prop_id = resolve_property_id(&effective_property);
                Statement::Indexed {
                    base: bound_base,
                    property: effective_property,
                    prop_id,
                    index,
                    value,
                }
            },
            ModifierIrStmt::Noop => Statement::Generic(ModifierIrStmt::Noop),
        };
        Some(prepared)
    }

    fn loop_body(
        &mut self,
        pattern: &LoopPattern,
        index_var: Option<&str>,
        items: &CompiledExpr,
        body: &[ModifierIrStmt],
        locals: &HashMap<String, Value>,
    ) -> Option<LoopBody> {
        // The executor restores only the iterator bindings. Other names can
        // carry between iterations, so start each specialized body without
        // outer constants for names the loop might assign.
        let mut modified = HashSet::new();
        collect_names(body, &mut modified);
        let mut locals = locals.clone();
        locals.retain(|name, _| !modified.contains(name));
        for name in pattern_names(pattern).iter().map(String::as_str).chain(index_var) {
            locals.remove(name);
        }
        if let LoopPattern::Single(name) = pattern
            && let CompiledExpr::Const(Value::List(values)) = items
            && values.len() <= MAX_FIXED_ITERATIONS
        {
            let mut bodies = Vec::with_capacity(values.len());
            for (index, value) in values.iter().enumerate() {
                let mut iteration = locals.clone();
                iteration.insert(name.clone(), value.clone());
                if let Some(index_var) = index_var {
                    iteration.insert(index_var.to_owned(), Value::Num(index as f64));
                }
                bodies.push(self.statements(body, &mut iteration)?);
            }
            Some(LoopBody::Fixed(bodies))
        } else {
            Some(LoopBody::Dynamic(self.statements(body, &mut locals)?))
        }
    }

    fn path(&mut self, base: &str, position: usize, property: &str) -> Arc<IndexPath> {
        let key = (base.to_owned(), position, property.to_owned());
        Arc::clone(
            self.paths.entry(key).or_insert_with(|| {
                Arc::new(IndexPath::bind(self.timeline, base, position, property))
            }),
        )
    }
}

impl IndexPath {
    #[inline(always)]
    pub(super) fn is_empty(&self) -> bool {
        self.dense.is_empty() && self.sparse.is_empty()
    }

    #[inline(always)]
    pub(super) fn get(&self, index: usize) -> Option<&Arc<Target>> {
        if let Some(slot) = self.dense.get(index) {
            return slot.as_ref();
        }
        if self.sparse.is_empty() {
            None
        } else {
            self.sparse.get(&index)
        }
    }

    pub(super) fn all_targets(&self, mut pred: impl FnMut(&Target) -> bool) -> bool {
        self.dense.iter().flatten().all(|t| pred(t)) && self.sparse.values().all(|t| pred(t))
    }

    fn bind(timeline: &Timeline, base: &str, position: usize, property: &str) -> Self {
        let suffix_at = base.match_indices('.').nth(position).map_or(base.len(), |(i, _)| i);
        let (stem, suffix) = base.split_at(suffix_at);
        let prefix = format!("{stem}__");
        let pairs: Vec<(usize, Arc<Target>)> = timeline
            .world
            .tracks
            .iter()
            .filter_map(|(label, entity)| {
                let index_text = label.strip_prefix(&prefix)?.strip_suffix(suffix)?;
                let index = index_text.parse::<usize>().ok()?;
                // The runtime spelling is canonical decimal with no leading zeroes.
                if index.to_string() != index_text {
                    return None;
                }
                let mut env_key = String::new();
                crate::timeline::env_keys::property_into(label, property, &mut env_key);
                Some((
                    index,
                    Arc::new(Target {
                        entity,
                        label: label.to_owned(),
                        env_key,
                        mirror_to_env: timeline.needs_env_override(label, property),
                    }),
                ))
            })
            .collect();

        let dense_limit =
            (pairs.len().saturating_mul(4).saturating_add(64)).min(MAX_DENSE_INDEX_LEN);
        let max_dense = pairs.iter().map(|(idx, _)| *idx).filter(|&idx| idx < dense_limit).max();
        let mut dense = match max_dense {
            Some(max_idx) => vec![None; max_idx + 1],
            None => Vec::new(),
        };
        let mut sparse = HashMap::new();
        for (idx, target) in pairs {
            if idx < dense.len() {
                dense[idx] = Some(target);
            } else {
                sparse.insert(idx, target);
            }
        }

        Self {
            base: base.to_owned(),
            position,
            dense,
            sparse,
        }
    }
}
