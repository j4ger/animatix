//! AST-to-HIR lowering with static type resolution and zero runtime `Dynamic`.

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use animatix_core::property::{PropertyValueKind, descriptor, descriptor_id};
use animatix_syntax::ast::{Expr, Stmt};
use animatix_syntax::typecheck::TypedProgram;

use crate::timeline::evolve::series::{BakedData, BakedSeries};

use super::hir::{
    ExprId, FnId, HirConst, HirExpr, HirFn, HirModule, HirTy, HostReadDesc, HostWriteDesc, SlotId,
    StmtId, TypedList,
};

mod builtins;
mod builtins_math;
mod expr;
mod stmt;

/// Errors produced during static HIR lowering or VM code generation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CompileError {
    UnsupportedExpr(String),
    UnsupportedStmt(String),
    UndefinedSymbol(String),
    TypeMismatch {
        context: String,
        expected: String,
        actual: String,
    },
    InvalidArity {
        name: String,
        expected: String,
        actual: usize,
    },
    InvalidFormat(String),
    CodegenOverflow(&'static str),
}

impl std::fmt::Display for CompileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnsupportedExpr(msg) => write!(f, "unsupported expression: {msg}"),
            Self::UnsupportedStmt(msg) => write!(f, "unsupported statement: {msg}"),
            Self::UndefinedSymbol(name) => write!(f, "undefined symbol: {name}"),
            Self::TypeMismatch {
                context,
                expected,
                actual,
            } => write!(f, "type mismatch in {context}: expected {expected}, got {actual}"),
            Self::InvalidArity {
                name,
                expected,
                actual,
            } => write!(f, "{name} expects {expected} arguments, got {actual}"),
            Self::InvalidFormat(msg) => write!(f, "invalid format template: {msg}"),
            Self::CodegenOverflow(msg) => write!(f, "codegen limit exceeded: {msg}"),
        }
    }
}

impl std::error::Error for CompileError {}

/// Static user function definition supplied to the compiler for lowering/inlining.
#[derive(Clone, Debug)]
pub struct UserFnDef {
    pub name: String,
    pub params: Vec<(String, HirTy)>,
    pub ret_ty: HirTy,
    pub body: Vec<Stmt>,
    pub tail: Option<Expr>,
}

/// Optional type-annotation & capture metadata side-table for a [`UserFnDef`].
///
/// Kept outside [`UserFnDef`] so existing callers constructing `UserFnDef` literals
/// remain unchanged while closures and unannotated `fn` definitions can be
/// monomorphized at call sites with static captures.
#[derive(Clone, Debug, Default)]
pub struct UserFnMeta {
    pub param_tys: Vec<Option<HirTy>>,
    pub ret_ty: Option<HirTy>,
    pub captures: Vec<(String, HirConst)>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct FnSpecKey {
    name: String,
    arg_tys: Vec<HirTy>,
    const_list_fp: Option<u64>,
}

fn hash_typed_list(list: &TypedList, hasher: &mut impl Hasher) {
    match list {
        TypedList::Scalar(v) => {
            0u8.hash(hasher);
            v.len().hash(hasher);
            for x in v.iter() {
                x.to_bits().hash(hasher);
            }
        },
        TypedList::Handle(v) => {
            1u8.hash(hasher);
            v.len().hash(hasher);
            for x in v.iter() {
                x.hash(hasher);
            }
        },
        TypedList::Vec2(v) => {
            2u8.hash(hasher);
            v.len().hash(hasher);
            for p in v.iter() {
                for x in p {
                    x.to_bits().hash(hasher);
                }
            }
        },
        TypedList::Vec3(v) => {
            3u8.hash(hasher);
            v.len().hash(hasher);
            for p in v.iter() {
                for x in p {
                    x.to_bits().hash(hasher);
                }
            }
        },
        TypedList::Vec4(v) => {
            4u8.hash(hasher);
            v.len().hash(hasher);
            for p in v.iter() {
                for x in p {
                    x.to_bits().hash(hasher);
                }
            }
        },
        TypedList::Str(v) => {
            5u8.hash(hasher);
            v.len().hash(hasher);
            for s in v.iter() {
                s.hash(hasher);
            }
        },
    }
}

fn const_list_args_fingerprint(const_list_args: &[Option<TypedList>]) -> Option<u64> {
    if const_list_args.iter().all(Option::is_none) {
        return None;
    }
    let mut hasher = DefaultHasher::new();
    const_list_args.len().hash(&mut hasher);
    for arg in const_list_args {
        match arg {
            None => 0u8.hash(&mut hasher),
            Some(list) => {
                1u8.hash(&mut hasher);
                hash_typed_list(list, &mut hasher);
            },
        }
    }
    Some(hasher.finish())
}

/// Static compilation bindings supplied by callers (`plot`, `evolve`, `always`).
#[derive(Clone, Debug, Default)]
pub struct CompileContext<'a> {
    /// Pre-declared typed slots `(name, ty, is_param, is_state)`.
    pub slots: Vec<(String, HirTy, bool, bool)>,
    /// Named compile-time constants (e.g. scene scalars, baked lists, colors).
    pub consts: HashMap<String, HirConst>,
    /// Named compile-time 2D constant lists (homogeneous rows of [`TypedList`]).
    pub nested_consts: HashMap<String, Vec<TypedList>>,
    /// Named baked simulation series accessible via `name(t)` or `name` (using `t`).
    pub series: HashMap<String, Arc<BakedSeries>>,
    /// User-defined pure functions available for static lowering & inlining.
    pub functions: HashMap<String, UserFnDef>,
    /// Optional monomorphization & capture metadata keyed by function name.
    pub fn_meta: HashMap<String, UserFnMeta>,
    /// Explicit host property types keyed by `(target, property)`.
    pub host_prop_types: HashMap<(String, String), HirTy>,
    /// Explicit host function return types keyed by function name.
    pub host_fn_returns: HashMap<String, HirTy>,
    /// Optional resolved `TypedProgram` side-table from Phase 1 typechecking.
    pub typed_program: Option<&'a TypedProgram>,
}

impl<'a> CompileContext<'a> {
    /// Add a typed parameter slot.
    pub fn with_param(mut self, name: impl Into<String>, ty: HirTy) -> Self {
        self.slots.push((name.into(), ty, true, false));
        self
    }

    /// Add a typed persistent state slot.
    pub fn with_state(mut self, name: impl Into<String>, ty: HirTy) -> Self {
        self.slots.push((name.into(), ty, false, true));
        self
    }

    /// Add a compile-time constant binding.
    pub fn with_const(mut self, name: impl Into<String>, val: HirConst) -> Self {
        self.consts.insert(name.into(), val);
        self
    }

    /// Add a baked series binding.
    pub fn with_series(mut self, name: impl Into<String>, series: Arc<BakedSeries>) -> Self {
        self.series.insert(name.into(), series);
        self
    }

    /// Add a user function definition.
    pub fn with_fn(mut self, def: UserFnDef) -> Self {
        self.functions.insert(def.name.clone(), def);
        self
    }

    /// Add an explicit host property type.
    pub fn with_host_prop(
        mut self,
        target: impl Into<String>,
        property: impl Into<String>,
        ty: HirTy,
    ) -> Self {
        self.host_prop_types.insert((target.into(), property.into()), ty);
        self
    }

    /// Add an explicit host function return type.
    pub fn with_host_fn(mut self, name: impl Into<String>, ret_ty: HirTy) -> Self {
        self.host_fn_returns.insert(name.into(), ret_ty);
        self
    }
}

/// Stateful AST-to-HIR lowerer.
pub struct Lowerer<'a> {
    pub(super) module: HirModule,
    pub(super) ctx: &'a CompileContext<'a>,
    scopes: Vec<HashMap<String, SlotId>>,
    scoped_const_scalars: Vec<HashMap<String, f64>>,
    scoped_const_lists: Vec<HashMap<String, TypedList>>,
    scoped_const_vals: Vec<HashMap<String, HirConst>>,
    lowered_fns: HashMap<FnSpecKey, FnId>,
    lowering_fns: Vec<FnSpecKey>,
    pub(super) pending_stmts: Vec<StmtId>,
}

impl<'a> Lowerer<'a> {
    pub fn new(ctx: &'a CompileContext<'a>) -> Self {
        let mut module = HirModule::default();
        let mut root_scope = HashMap::new();
        for (name, ty, is_param, is_state) in &ctx.slots {
            let slot = module.push_slot(name.clone(), *ty, *is_param, *is_state);
            root_scope.insert(name.clone(), slot);
        }
        Self {
            module,
            ctx,
            scopes: vec![root_scope],
            scoped_const_scalars: vec![HashMap::new()],
            scoped_const_lists: vec![HashMap::new()],
            scoped_const_vals: vec![HashMap::new()],
            lowered_fns: HashMap::new(),
            lowering_fns: Vec::new(),
            pending_stmts: Vec::new(),
        }
    }

    pub fn lower_expr_root(mut self, expr: &Expr) -> Result<HirModule, CompileError> {
        let out = self.lower_expr(expr)?;
        let stmts = std::mem::take(&mut self.pending_stmts);
        self.module.body.extend(stmts);
        self.module.output = Some(out);
        Ok(self.module)
    }

    pub fn lower_block_root(
        mut self,
        stmts: &[Stmt],
        tail: Option<&Expr>,
    ) -> Result<HirModule, CompileError> {
        let lowered = self.lower_stmts(stmts)?;
        self.module.body.extend(lowered);
        if let Some(tail_expr) = tail {
            let out = self.lower_expr(tail_expr)?;
            let extra = std::mem::take(&mut self.pending_stmts);
            self.module.body.extend(extra);
            self.module.output = Some(out);
        }
        Ok(self.module)
    }

    pub(super) fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
        self.scoped_const_scalars.push(HashMap::new());
        self.scoped_const_lists.push(HashMap::new());
        self.scoped_const_vals.push(HashMap::new());
    }

    pub(super) fn pop_scope(&mut self) {
        self.scopes.pop();
        self.scoped_const_scalars.pop();
        self.scoped_const_lists.pop();
        self.scoped_const_vals.pop();
    }

    pub(super) fn record_const_scalar(&mut self, name: String, value: f64) {
        if let Some(scope) = self.scoped_const_scalars.last_mut() {
            scope.insert(name, value);
        }
    }

    pub(super) fn lookup_const_scalar(&self, name: &str) -> Option<f64> {
        for scope in self.scoped_const_scalars.iter().rev() {
            if let Some(&v) = scope.get(name) {
                return Some(v);
            }
        }
        for scope in self.scoped_const_vals.iter().rev() {
            if let Some(HirConst::Scalar(v)) = scope.get(name) {
                return Some(*v);
            }
        }
        match self.ctx.consts.get(name) {
            Some(HirConst::Scalar(v)) => Some(*v),
            _ => None,
        }
    }

    pub(super) fn record_const_list(&mut self, name: String, value: TypedList) {
        if let Some(scope) = self.scoped_const_lists.last_mut() {
            scope.insert(name, value);
        }
    }

    pub(super) fn lookup_const_list(&self, name: &str) -> Option<&TypedList> {
        for scope in self.scoped_const_lists.iter().rev() {
            if let Some(list) = scope.get(name) {
                return Some(list);
            }
        }
        match self.ctx.consts.get(name) {
            Some(HirConst::List(list)) => Some(list),
            _ => None,
        }
    }

    pub(super) fn record_const_val(&mut self, name: String, value: HirConst) {
        if let Some(scope) = self.scoped_const_vals.last_mut() {
            scope.insert(name, value);
        }
    }

    pub(super) fn lookup_const_val(&self, name: &str) -> Option<&HirConst> {
        for scope in self.scoped_const_vals.iter().rev() {
            if let Some(val) = scope.get(name) {
                return Some(val);
            }
        }
        self.ctx.consts.get(name)
    }

    pub(super) fn try_eval_const_index(&self, expr: &Expr) -> Option<i64> {
        match expr {
            Expr::Num(n) if n.is_finite() && n.fract() == 0.0 => Some(*n as i64),
            Expr::Unary(animatix_syntax::ast::UnaryOp::Neg, inner) => {
                self.try_eval_const_index(inner).map(|v| -v)
            },
            Expr::Ident(name) => {
                let n = self.lookup_const_scalar(name)?;
                if n.is_finite() && n.fract() == 0.0 {
                    Some(n as i64)
                } else {
                    None
                }
            },
            _ => None,
        }
    }

    pub(super) fn bind_slot(&mut self, name: String, ty: HirTy) -> SlotId {
        let slot = self.module.push_slot(name.clone(), ty, false, false);
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name, slot);
        }
        slot
    }

    pub(super) fn lookup_slot(&self, name: &str) -> Option<SlotId> {
        for scope in self.scopes.iter().rev() {
            if let Some(&slot) = scope.get(name) {
                return Some(slot);
            }
        }
        None
    }

    pub(super) fn resolve_host_prop_ty(&self, target: &str, prop: &str) -> HirTy {
        if let Some(&ty) = self.ctx.host_prop_types.get(&(target.to_string(), prop.to_string())) {
            return ty;
        }
        if let Some(tp) = self.ctx.typed_program {
            let dotted = format!("{target}.{prop}");
            if let Some(st) = tp.symbol_types.get(&dotted)
                && let Some(ht) = HirTy::from_syntax_type(st)
            {
                return ht;
            }
        }
        if let Some(desc) = descriptor(prop) {
            return match desc.value_kind {
                PropertyValueKind::F32 | PropertyValueKind::U32 => HirTy::Scalar,
                PropertyValueKind::Bool => HirTy::Bool,
                PropertyValueKind::Vec2 => HirTy::Vec2,
                PropertyValueKind::Vec4 => HirTy::Vec4,
                PropertyValueKind::String => HirTy::Str,
                PropertyValueKind::PointList => HirTy::ListVec2,
                PropertyValueKind::Generic => HirTy::Scalar,
            };
        }
        HirTy::Scalar
    }

    pub(super) fn make_host_read(&mut self, target: &str, prop: &str) -> ExprId {
        let ty = self.resolve_host_prop_ty(target, prop);
        let desc = HostReadDesc {
            target: target.to_string(),
            property: prop.to_string(),
            property_id: descriptor_id(prop),
            ty,
            entity_id: None,
            parent_entity_id: None,
            parent_property_id: None,
            subchannel_idx: None,
        };
        let id = self.module.intern_host_read(desc);
        self.module.push_expr(HirExpr::HostRead(id), ty)
    }

    pub(super) fn make_host_write_desc(
        &self,
        target: &str,
        prop: &str,
        val_ty: HirTy,
    ) -> HostWriteDesc {
        HostWriteDesc {
            target: target.to_string(),
            property: prop.to_string(),
            property_id: descriptor_id(prop),
            ty: val_ty,
            entity_id: None,
            needs_env_override: None,
            is_object_binding: false,
        }
    }

    pub(super) fn series_hir_ty(series: &BakedSeries) -> HirTy {
        match series.data {
            BakedData::Number(_) => HirTy::Scalar,
            BakedData::Vec2(_) => HirTy::Vec2,
            BakedData::Vec3(_) => HirTy::Vec3,
            BakedData::Bool(_) => HirTy::Bool,
        }
    }

    pub(super) fn ensure_user_fn(
        &mut self,
        name: &str,
        arg_tys: &[HirTy],
        const_list_args: &[Option<TypedList>],
    ) -> Result<Option<(FnId, HirTy)>, CompileError> {
        let Some(def) = self.ctx.functions.get(name) else {
            return Ok(None);
        };
        if arg_tys.len() != def.params.len() || const_list_args.len() != def.params.len() {
            return Err(CompileError::InvalidArity {
                name: name.to_string(),
                expected: def.params.len().to_string(),
                actual: arg_tys.len(),
            });
        }
        let meta = self.ctx.fn_meta.get(name);
        if let Some(m) = meta {
            for (i, ((p_name, _), &actual_ty)) in def.params.iter().zip(arg_tys.iter()).enumerate()
            {
                if let Some(Some(expected_ty)) = m.param_tys.get(i)
                    && *expected_ty != actual_ty
                {
                    return Err(CompileError::TypeMismatch {
                        context: format!("parameter `{p_name}` of `{name}`"),
                        expected: format!("{expected_ty:?}"),
                        actual: format!("{actual_ty:?}"),
                    });
                }
            }
        } else {
            for ((p_name, expected_ty), &actual_ty) in def.params.iter().zip(arg_tys.iter()) {
                if *expected_ty != actual_ty {
                    return Err(CompileError::TypeMismatch {
                        context: format!("parameter `{p_name}` of `{name}`"),
                        expected: format!("{expected_ty:?}"),
                        actual: format!("{actual_ty:?}"),
                    });
                }
            }
        }

        let spec_key = FnSpecKey {
            name: name.to_string(),
            arg_tys: arg_tys.to_vec(),
            const_list_fp: const_list_args_fingerprint(const_list_args),
        };
        if let Some(&fn_id) = self.lowered_fns.get(&spec_key) {
            let ret_ty = self.module.functions[fn_id.0 as usize].ret_ty;
            return Ok(Some((fn_id, ret_ty)));
        }
        if self.lowering_fns.iter().any(|k| k == &spec_key) {
            return Err(CompileError::UnsupportedExpr(format!(
                "recursive user function `{name}` is not supported in static HIR"
            )));
        }
        self.lowering_fns.push(spec_key.clone());
        let saved_scopes = std::mem::take(&mut self.scopes);
        let saved_const_scalars = std::mem::take(&mut self.scoped_const_scalars);
        let saved_const_lists = std::mem::take(&mut self.scoped_const_lists);
        let saved_const_vals = std::mem::take(&mut self.scoped_const_vals);
        let saved_pending = std::mem::take(&mut self.pending_stmts);

        let mut fn_scope = HashMap::new();
        let mut const_scalars = HashMap::new();
        let mut const_lists = HashMap::new();
        let mut const_vals = HashMap::new();
        if let Some(m) = meta {
            for (c_name, c_val) in &m.captures {
                match c_val {
                    HirConst::Scalar(v) => {
                        const_scalars.insert(c_name.clone(), *v);
                        const_vals.insert(c_name.clone(), c_val.clone());
                    },
                    HirConst::List(list) => {
                        const_lists.insert(c_name.clone(), list.clone());
                        const_vals.insert(c_name.clone(), c_val.clone());
                    },
                    other => {
                        const_vals.insert(c_name.clone(), other.clone());
                    },
                }
            }
        }

        let mut param_slots = Vec::with_capacity(def.params.len());
        for (i, (p_name, _)) in def.params.iter().enumerate() {
            if let Some(const_list) = &const_list_args[i] {
                const_lists.insert(p_name.clone(), const_list.clone());
            } else {
                let p_ty = arg_tys[i];
                let slot = self.module.push_slot(p_name.clone(), p_ty, false, false);
                fn_scope.insert(p_name.clone(), slot);
                param_slots.push(slot);
            }
        }
        self.scopes.push(fn_scope);
        self.scoped_const_scalars.push(const_scalars);
        self.scoped_const_lists.push(const_lists);
        self.scoped_const_vals.push(const_vals);

        let body_res = self.lower_stmts(&def.body);
        let tail_res = match (&body_res, &def.tail) {
            (Ok(_), Some(tail_expr)) => self.lower_expr(tail_expr).map(Some),
            (Ok(_), None) => Ok(None),
            (Err(e), _) => Err(e.clone()),
        };
        let extra_pending = std::mem::take(&mut self.pending_stmts);

        self.scopes = saved_scopes;
        self.scoped_const_scalars = saved_const_scalars;
        self.scoped_const_lists = saved_const_lists;
        self.scoped_const_vals = saved_const_vals;
        self.pending_stmts = saved_pending;
        self.lowering_fns.pop();

        let mut body = body_res?;
        body.extend(extra_pending);
        let tail = tail_res?;

        let fallback_ret_ty = meta.and_then(|m| m.ret_ty).unwrap_or(def.ret_ty);
        let inferred_ret_ty = if let Some(tail_id) = tail {
            self.module.expr(tail_id).ty
        } else {
            let mut found_ty = None;
            for &stmt_id in &body {
                if let super::hir::HirStmt::Return(Some(ret_expr)) = self.module.stmt(stmt_id) {
                    let ty = self.module.expr(*ret_expr).ty;
                    match found_ty {
                        None => found_ty = Some(ty),
                        Some(prev) if prev == ty => {},
                        Some(_) => {
                            found_ty = None;
                            break;
                        },
                    }
                }
            }
            found_ty.unwrap_or(fallback_ret_ty)
        };
        if let Some(Some(expected_ret)) = meta.map(|m| m.ret_ty)
            && inferred_ret_ty != expected_ret
        {
            return Err(CompileError::TypeMismatch {
                context: format!("return type of `{name}`"),
                expected: format!("{expected_ret:?}"),
                actual: format!("{inferred_ret_ty:?}"),
            });
        }

        let fn_id = FnId(self.module.functions.len() as u16);
        self.module.functions.push(HirFn {
            name: def.name.clone(),
            param_slots,
            ret_ty: inferred_ret_ty,
            body,
            tail,
        });
        self.lowered_fns.insert(spec_key, fn_id);
        Ok(Some((fn_id, inferred_ret_ty)))
    }
}
