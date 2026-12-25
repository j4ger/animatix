//! Typed Arena HIR for the unified static-typed Animatix compiler.
//!
//! All expressions and statements carry concrete static [`HirTy`] types—there is
//! zero runtime `Dynamic` type tag anywhere in this IR or the downstream VM.

use std::sync::Arc;

use animatix_core::property::PropertyId;
use animatix_syntax::typing::Type as SyntaxType;

use crate::timeline::EntityId;

use crate::timeline::evolve::BakedSeries;

/// Zero-`Dynamic` static type system for the unified compiler and dual-rail VM.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HirTy {
    Unit,
    Scalar,
    Bool,
    Vec2,
    Vec3,
    Vec4,
    Str,
    ListScalar,
    ListVec2,
    ListVec3,
    ListVec4,
    ListStr,
    ListHandle,
    Handle,
}

impl HirTy {
    /// Number of contiguous `f64` registers occupied on the F-rail (`0` for Unit/Obj).
    #[inline]
    pub const fn f_width(self) -> u16 {
        match self {
            Self::Scalar | Self::Bool => 1,
            Self::Vec2 => 2,
            Self::Vec3 => 3,
            Self::Vec4 => 4,
            Self::Unit
            | Self::Str
            | Self::ListScalar
            | Self::ListVec2
            | Self::ListVec3
            | Self::ListVec4
            | Self::ListStr
            | Self::ListHandle
            | Self::Handle => 0,
        }
    }

    /// Whether values of this type reside on the O-rail (object register file).
    #[inline]
    pub const fn is_obj(self) -> bool {
        matches!(
            self,
            Self::Str
                | Self::ListScalar
                | Self::ListVec2
                | Self::ListVec3
                | Self::ListVec4
                | Self::ListStr
                | Self::ListHandle
                | Self::Handle
        )
    }

    /// Whether this type is a numeric vector (`Vec2`, `Vec3`, or `Vec4`).
    #[inline]
    pub const fn is_vec(self) -> bool {
        matches!(self, Self::Vec2 | Self::Vec3 | Self::Vec4)
    }

    /// Element type if this is a homogeneous `List*` type.
    #[inline]
    pub const fn list_elem_ty(self) -> Option<Self> {
        match self {
            Self::ListScalar => Some(Self::Scalar),
            Self::ListVec2 => Some(Self::Vec2),
            Self::ListVec3 => Some(Self::Vec3),
            Self::ListVec4 => Some(Self::Vec4),
            Self::ListStr => Some(Self::Str),
            Self::ListHandle => Some(Self::Handle),
            _ => None,
        }
    }

    /// Homogeneous list type for a given element type.
    #[inline]
    pub const fn list_of(elem: Self) -> Option<Self> {
        match elem {
            Self::Scalar => Some(Self::ListScalar),
            Self::Vec2 => Some(Self::ListVec2),
            Self::Vec3 => Some(Self::ListVec3),
            Self::Vec4 => Some(Self::ListVec4),
            Self::Str => Some(Self::ListStr),
            Self::Handle => Some(Self::ListHandle),
            _ => None,
        }
    }

    /// Vector type for a lane count of 2, 3, or 4.
    #[inline]
    pub const fn vec_of_len(len: usize) -> Option<Self> {
        match len {
            2 => Some(Self::Vec2),
            3 => Some(Self::Vec3),
            4 => Some(Self::Vec4),
            _ => None,
        }
    }

    /// Convert a resolved syntax `Type` into a concrete `HirTy`.
    pub fn from_syntax_type(ty: &SyntaxType) -> Option<Self> {
        match ty {
            SyntaxType::Unit => Some(Self::Unit),
            SyntaxType::Num | SyntaxType::Duration => Some(Self::Scalar),
            SyntaxType::Bool => Some(Self::Bool),
            SyntaxType::Vec2 => Some(Self::Vec2),
            SyntaxType::Vec3 => Some(Self::Vec3),
            SyntaxType::Vec4 | SyntaxType::Color => Some(Self::Vec4),
            SyntaxType::Str | SyntaxType::Enum(_) => Some(Self::Str),
            SyntaxType::Actor(_)
            | SyntaxType::Component(_)
            | SyntaxType::Scene
            | SyntaxType::FaceSet(_)
            | SyntaxType::Timeline
            | SyntaxType::Easing => Some(Self::Handle),
            SyntaxType::List(inner) => Self::from_syntax_type(inner).and_then(Self::list_of),
            SyntaxType::Tuple(elems) => match elems.as_slice() {
                [] => Some(Self::Unit),
                [a, b] if is_numeric_syntax(a) && is_numeric_syntax(b) => Some(Self::Vec2),
                [a, b, c]
                    if is_numeric_syntax(a) && is_numeric_syntax(b) && is_numeric_syntax(c) =>
                {
                    Some(Self::Vec3)
                },
                [a, b, c, d]
                    if is_numeric_syntax(a)
                        && is_numeric_syntax(b)
                        && is_numeric_syntax(c)
                        && is_numeric_syntax(d) =>
                {
                    Some(Self::Vec4)
                },
                _ => None,
            },
            SyntaxType::Any
            | SyntaxType::Error
            | SyntaxType::Union(_)
            | SyntaxType::Function { .. } => None,
        }
    }
}

fn is_numeric_syntax(ty: &SyntaxType) -> bool {
    matches!(ty, SyntaxType::Num | SyntaxType::Duration)
}

/// Compact homogeneous list storage with zero per-element enum tagging.
#[derive(Clone, Debug, PartialEq)]
pub enum TypedList {
    Scalar(Arc<[f64]>),
    Vec2(Arc<[[f64; 2]]>),
    Vec3(Arc<[[f64; 3]]>),
    Vec4(Arc<[[f64; 4]]>),
    Str(Arc<[Arc<str>]>),
    Handle(Arc<[u64]>),
}

impl TypedList {
    /// Static `HirTy` of this list.
    #[inline]
    pub fn ty(&self) -> HirTy {
        match self {
            Self::Scalar(_) => HirTy::ListScalar,
            Self::Vec2(_) => HirTy::ListVec2,
            Self::Vec3(_) => HirTy::ListVec3,
            Self::Vec4(_) => HirTy::ListVec4,
            Self::Str(_) => HirTy::ListStr,
            Self::Handle(_) => HirTy::ListHandle,
        }
    }

    /// Number of elements in the list.
    #[inline]
    pub fn len(&self) -> usize {
        match self {
            Self::Scalar(v) => v.len(),
            Self::Vec2(v) => v.len(),
            Self::Vec3(v) => v.len(),
            Self::Vec4(v) => v.len(),
            Self::Str(v) => v.len(),
            Self::Handle(v) => v.len(),
        }
    }

    /// Whether the list has zero elements.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Sum of elements for a scalar list.
    #[inline]
    pub fn sum_scalar(&self) -> Option<f64> {
        match self {
            Self::Scalar(v) => Some(v.iter().copied().sum()),
            _ => None,
        }
    }

    /// Minimum element for a non-empty scalar list (propagates `NaN`).
    #[inline]
    pub fn min_scalar(&self) -> Option<f64> {
        match self {
            Self::Scalar(v) => {
                let &first = v.first()?;
                let mut best = first;
                for &x in &v[1..] {
                    if x.is_nan() || best.is_nan() {
                        return Some(f64::NAN);
                    }
                    if x < best {
                        best = x;
                    }
                }
                Some(best)
            },
            _ => None,
        }
    }

    /// Maximum element for a non-empty scalar list (propagates `NaN`).
    #[inline]
    pub fn max_scalar(&self) -> Option<f64> {
        match self {
            Self::Scalar(v) => {
                let &first = v.first()?;
                let mut best = first;
                for &x in &v[1..] {
                    if x.is_nan() || best.is_nan() {
                        return Some(f64::NAN);
                    }
                    if x > best {
                        best = x;
                    }
                }
                Some(best)
            },
            _ => None,
        }
    }

    /// Extract a constant element at `idx` as a [`HirConst`].
    #[inline]
    pub fn const_elem(&self, idx: usize) -> Option<HirConst> {
        match self {
            Self::Scalar(v) => v.get(idx).copied().map(HirConst::Scalar),
            Self::Vec2(v) => v.get(idx).copied().map(HirConst::Vec2),
            Self::Vec3(v) => v.get(idx).copied().map(HirConst::Vec3),
            Self::Vec4(v) => v.get(idx).copied().map(HirConst::Vec4),
            Self::Str(v) => v.get(idx).cloned().map(HirConst::Str),
            Self::Handle(v) => v.get(idx).copied().map(HirConst::Handle),
        }
    }
}

/// Arena handle for an expression node in [`HirModule`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ExprId(pub u32);

/// Arena handle for a statement node in [`HirModule`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StmtId(pub u32);

/// Identifier for a typed slot (parameter, state variable, or local variable).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SlotId(pub u16);

/// Identifier for a baked simulation series in [`HirModule::series`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SeriesId(pub u16);

/// Identifier for a host property read descriptor in [`HirModule::host_reads`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct HostReadId(pub u16);

/// Identifier for a host property write descriptor in [`HirModule::host_writes`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct HostWriteId(pub u16);

/// Identifier for a compiled `format()` template spec in [`HirModule::format_specs`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FormatSpecId(pub u16);

/// Identifier for a user function in [`HirModule::functions`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FnId(pub u16);

/// Metadata for a typed variable/parameter/state slot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlotInfo {
    pub name: String,
    pub ty: HirTy,
    pub is_param: bool,
    pub is_state: bool,
}

/// Compile-time resolved host property read target.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct HostReadDesc {
    pub target: String,
    pub property: String,
    pub property_id: Option<PropertyId>,
    pub ty: HirTy,
    /// Pre-resolved `World` entity ID for direct O(1) override lookup.
    pub entity_id: Option<EntityId>,
    /// Pre-resolved parent entity/property/channel for sub-channel reads (`actor.size.x`).
    pub parent_entity_id: Option<EntityId>,
    pub parent_property_id: Option<PropertyId>,
    pub subchannel_idx: Option<u8>,
}

/// Compile-time resolved host property write target.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct HostWriteDesc {
    pub target: String,
    pub property: String,
    pub property_id: Option<PropertyId>,
    pub ty: HirTy,
    /// Pre-resolved `World` entity ID for direct O(1) override writes.
    pub entity_id: Option<EntityId>,
    /// Pre-computed `timeline.needs_env_override(target, property)` decision (`None` = compute dynamically).
    pub needs_env_override: Option<bool>,
    /// Whether the target root is an object binding in `env_base`.
    pub is_object_binding: bool,
}

/// One segment of a compile-time parsed `format()` template.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum FormatPart {
    Literal(Arc<str>),
    Arg {
        arg_idx: u16,
        ty: HirTy,
        spec: animatix_core::format::FormatArgSpec,
    },
}

/// Pre-parsed `format()` specification with statically typed argument slots.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FormatSpec {
    pub parts: Vec<FormatPart>,
}

/// Static compile-time constant value.
#[derive(Clone, Debug, PartialEq)]
pub enum HirConst {
    Unit,
    Scalar(f64),
    Bool(bool),
    Vec2([f64; 2]),
    Vec3([f64; 3]),
    Vec4([f64; 4]),
    Str(Arc<str>),
    List(TypedList),
    Handle(u64),
}

impl HirConst {
    /// Static `HirTy` of this constant.
    #[inline]
    pub fn ty(&self) -> HirTy {
        match self {
            Self::Unit => HirTy::Unit,
            Self::Scalar(_) => HirTy::Scalar,
            Self::Bool(_) => HirTy::Bool,
            Self::Vec2(_) => HirTy::Vec2,
            Self::Vec3(_) => HirTy::Vec3,
            Self::Vec4(_) => HirTy::Vec4,
            Self::Str(_) => HirTy::Str,
            Self::List(l) => l.ty(),
            Self::Handle(_) => HirTy::Handle,
        }
    }
}

/// Unary operations supported in the HIR.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HirUnaryOp {
    Neg,
    Not,
    Sin,
    Cos,
    Tan,
    Sqrt,
    Exp,
    Ln,
    Abs,
    Floor,
    Ceil,
    Round,
    VecLen,
    VecNorm,
    SumVec,
    Scalar(animatix_core::builtins::scalar::ScalarOp),
}

/// Binary operations supported in the HIR.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HirBinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    Eq,
    Neq,
    Lt,
    Gt,
    Lte,
    Gte,
    And,
    Or,
    Min,
    Max,
    Dot,
    Cross,
    Distance,
    VecScale,
    StrConcat,
    StrEq,
    StrNeq,
    Scalar(animatix_core::builtins::scalar::ScalarOp),
}

/// Ternary operations supported in the HIR.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HirTernaryOp {
    MulAdd,
    Clamp,
    Lerp,
    Select,
    Scalar(animatix_core::builtins::scalar::ScalarOp),
}

/// Typed expression node stored in [`HirModule::exprs`].
#[derive(Clone, Debug)]
pub struct HirExprNode {
    pub expr: HirExpr,
    pub ty: HirTy,
}

/// Expression variants in the typed arena HIR.
#[derive(Clone, Debug)]
pub enum HirExpr {
    Const(HirConst),
    LoadSlot(SlotId),
    HostRead(HostReadId),
    Unary {
        op: HirUnaryOp,
        arg: ExprId,
    },
    Binary {
        op: HirBinaryOp,
        lhs: ExprId,
        rhs: ExprId,
    },
    Ternary {
        op: HirTernaryOp,
        a: ExprId,
        b: ExprId,
        c: ExprId,
    },
    MakeVec(Vec<ExprId>),
    Extract {
        vec: ExprId,
        lane: u8,
    },
    MakeList {
        elem_ty: HirTy,
        items: Vec<ExprId>,
    },
    IndexList {
        list: ExprId,
        index: ExprId,
    },
    ListLen(ExprId),
    SumList(ExprId),
    ListMin(ExprId),
    ListMax(ExprId),
    SampleSeries {
        series: SeriesId,
        time: ExprId,
        component: Option<u8>,
    },
    CurveAt {
        curve: ExprId,
        t: ExprId,
    },
    CurveSmooth {
        curve: ExprId,
        t: ExprId,
        tau: ExprId,
    },
    Format {
        spec: FormatSpecId,
        args: Vec<ExprId>,
    },
    CallFn {
        func: FnId,
        args: Vec<ExprId>,
    },
    HostCall {
        name: String,
        args: Vec<ExprId>,
    },
}

/// Static or dynamic numeric range form for [`HirStmt::ForRange`].
#[derive(Clone, Debug)]
pub enum RangeKind {
    /// `range(start, end, step)` (half-open `[start, end)`).
    Step {
        start: ExprId,
        end: ExprId,
        step: ExprId,
    },
    /// `linspace(start, end, count)` (inclusive endpoints when `count >= 2`).
    Linspace {
        start: ExprId,
        end: ExprId,
        count: ExprId,
    },
}

/// Statement variants in the typed arena HIR.
#[derive(Clone, Debug)]
pub enum HirStmt {
    StoreSlot {
        slot: SlotId,
        value: ExprId,
    },
    HostWrite {
        target: HostWriteId,
        value: ExprId,
    },
    If {
        cond: ExprId,
        then_body: Vec<StmtId>,
        else_body: Vec<StmtId>,
    },
    ForRange {
        var_slot: SlotId,
        index_slot: Option<SlotId>,
        kind: RangeKind,
        body: Vec<StmtId>,
    },
    ForList {
        var_slot: SlotId,
        index_slot: Option<SlotId>,
        list: ExprId,
        body: Vec<StmtId>,
    },
    Return(Option<ExprId>),
    Expr(ExprId),
}

/// Lowered user function body ready for inlining or compilation.
#[derive(Clone, Debug)]
pub struct HirFn {
    pub name: String,
    pub param_slots: Vec<SlotId>,
    pub ret_ty: HirTy,
    pub body: Vec<StmtId>,
    pub tail: Option<ExprId>,
}

/// Arena-backed HIR module containing expressions, statements, slots, and tables.
#[derive(Clone, Debug, Default)]
pub struct HirModule {
    pub exprs: Vec<HirExprNode>,
    pub stmts: Vec<HirStmt>,
    pub slots: Vec<SlotInfo>,
    pub series: Vec<Arc<BakedSeries>>,
    pub host_reads: Vec<HostReadDesc>,
    pub host_writes: Vec<HostWriteDesc>,
    pub format_specs: Vec<FormatSpec>,
    pub functions: Vec<HirFn>,
    pub body: Vec<StmtId>,
    pub output: Option<ExprId>,
    pub param_slots: Vec<SlotId>,
}

impl HirModule {
    /// Allocate a new typed expression node and return its handle.
    #[inline]
    pub fn push_expr(&mut self, expr: HirExpr, ty: HirTy) -> ExprId {
        let id = ExprId(self.exprs.len() as u32);
        self.exprs.push(HirExprNode { expr, ty });
        id
    }

    /// Allocate a new statement node and return its handle.
    #[inline]
    pub fn push_stmt(&mut self, stmt: HirStmt) -> StmtId {
        let id = StmtId(self.stmts.len() as u32);
        self.stmts.push(stmt);
        id
    }

    /// Allocate a new typed slot and return its handle.
    #[inline]
    pub fn push_slot(
        &mut self,
        name: impl Into<String>,
        ty: HirTy,
        is_param: bool,
        is_state: bool,
    ) -> SlotId {
        let id = SlotId(self.slots.len() as u16);
        self.slots.push(SlotInfo {
            name: name.into(),
            ty,
            is_param,
            is_state,
        });
        if is_param {
            self.param_slots.push(id);
        }
        id
    }

    /// Intern a `BakedSeries` reference by content identity.
    pub fn intern_series(&mut self, series: Arc<BakedSeries>) -> SeriesId {
        let identity = series.content_identity();
        if let Some(pos) = self.series.iter().position(|existing| {
            Arc::ptr_eq(existing, &series) || existing.content_identity() == identity
        }) {
            return SeriesId(pos as u16);
        }
        let id = SeriesId(self.series.len() as u16);
        self.series.push(series);
        id
    }

    /// Intern a host property read descriptor.
    pub fn intern_host_read(&mut self, desc: HostReadDesc) -> HostReadId {
        if let Some(pos) = self.host_reads.iter().position(|d| d == &desc) {
            return HostReadId(pos as u16);
        }
        let id = HostReadId(self.host_reads.len() as u16);
        self.host_reads.push(desc);
        id
    }

    /// Intern a host property write descriptor.
    pub fn intern_host_write(&mut self, desc: HostWriteDesc) -> HostWriteId {
        if let Some(pos) = self.host_writes.iter().position(|d| d == &desc) {
            return HostWriteId(pos as u16);
        }
        let id = HostWriteId(self.host_writes.len() as u16);
        self.host_writes.push(desc);
        id
    }

    /// Intern a compiled `format()` specification.
    pub fn intern_format_spec(&mut self, spec: FormatSpec) -> FormatSpecId {
        if let Some(pos) = self.format_specs.iter().position(|s| s == &spec) {
            return FormatSpecId(pos as u16);
        }
        let id = FormatSpecId(self.format_specs.len() as u16);
        self.format_specs.push(spec);
        id
    }

    /// Look up an expression node by handle.
    #[inline]
    pub fn expr(&self, id: ExprId) -> &HirExprNode {
        &self.exprs[id.0 as usize]
    }

    /// Look up a statement node by handle.
    #[inline]
    pub fn stmt(&self, id: StmtId) -> &HirStmt {
        &self.stmts[id.0 as usize]
    }

    /// Look up a slot's metadata by handle.
    #[inline]
    pub fn slot(&self, id: SlotId) -> &SlotInfo {
        &self.slots[id.0 as usize]
    }
}
