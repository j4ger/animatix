//! Scene-bound optimization of modifier loops and indexed assignments.

mod fold;
mod plan;
mod runtime;
mod slots;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::sync::Arc;

use animatix_core::property::PropertyId;

use super::exec::ModifierGeometry;
use super::fast_program::FastValueExpr;
use super::{CompiledExpr, ModifierIrProgram, ModifierIrStmt};
use crate::ast::LoopPattern;
use crate::timeline::env::EnvMap;
use crate::timeline::{EntityId, Value};

pub(crate) struct PreparedModifiers {
    pub(crate) source: Arc<ModifierIrProgram>,
    env_base: Arc<EnvMap>,
    guards: Vec<(String, Value)>,
    actor_roots: Vec<String>,
    fast_builtins: Vec<String>,
    statements: Vec<Statement>,
    locals: slots::Locals,
}

enum Statement {
    Generic(ModifierIrStmt),
    StoreLocal(usize, CompiledExpr),
    FastStoreLocal(usize, Box<PreparedFastExpr>),
    Assign(Box<PreparedAssign>),
    FastAssign(Box<PreparedFastAssign>),
    Unrolled(Vec<Vec<Statement>>),
    Branch {
        condition: CompiledExpr,
        yes: Vec<Statement>,
        no: Vec<Statement>,
    },
    Loop {
        pattern: LoopPattern,
        index_var: Option<String>,
        items: CompiledExpr,
        body: LoopBody,
    },
    Indexed {
        base: Arc<IndexPath>,
        property: String,
        prop_id: Option<PropertyId>,
        value: CompiledExpr,
        index: Index,
    },
    FastIndexed(Box<PreparedFastIndexed>),
}

struct StaticTarget {
    entity: Option<EntityId>,
    label: String,
    root: String,
    authored_target_key: String,
    authored_property: String,
    prop_id: Option<PropertyId>,
    property: String,
    env_key: String,
    may_be_object: bool,
    mirror_to_env: bool,
}

struct PreparedAssign {
    target: StaticTarget,
    value: CompiledExpr,
}

enum FastSlotSource {
    Env {
        name: String,
        truthy_only: bool,
    },
    Local {
        index: usize,
        name: String,
        truthy_only: bool,
    },
}

struct PreparedFastExpr {
    expr: FastValueExpr,
    slots: Vec<FastSlotSource>,
    builtin_names: Vec<String>,
    verify_builtins_per_stmt: bool,
    fallback_value: CompiledExpr,
}

struct PreparedFastAssign {
    target: StaticTarget,
    fast: PreparedFastExpr,
}

enum FastIndex {
    Bound(Arc<Target>),
    Fixed(usize),
    Dynamic(CompiledExpr),
    FastDynamic(PreparedFastExpr),
}

struct PreparedFastIndexed {
    base: Arc<IndexPath>,
    property: String,
    prop_id: Option<PropertyId>,
    fast_value: PreparedFastExpr,
    index: FastIndex,
}

enum LoopBody {
    Fixed(Vec<Vec<Statement>>),
    Dynamic(Vec<Statement>),
}

enum Index {
    Bound(Arc<Target>),
    Fixed(usize),
    Dynamic(CompiledExpr),
}

struct IndexPath {
    base: String,
    position: usize,
    dense: Vec<Option<Arc<Target>>>,
    sparse: HashMap<usize, Arc<Target>>,
}

struct Target {
    entity: EntityId,
    label: String,
    env_key: String,
    mirror_to_env: bool,
}

pub(crate) use plan::prepare;
