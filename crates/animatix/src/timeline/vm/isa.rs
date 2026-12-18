//! 8-byte Dual-Rail Register VM instruction set architecture (ISA) and compiled program layout.
//!
//! Every instruction is strictly 8 bytes (`#[repr(C)]`), with zero runtime type tags:
//! - F-rail: contiguous `f64` registers for `Scalar`, `Bool` (`0.0`/`1.0`), `Vec2`/`Vec3`/`Vec4`.
//! - O-rail: typed [`ObjVal`] registers for `Str`, [`TypedList`], and `Handle`.

use std::sync::Arc;

use crate::timeline::compiler::{FormatSpec, HirTy, HostReadDesc, HostWriteDesc, TypedList};
use crate::timeline::evolve::BakedSeries;

/// Monomorphic 1-byte opcodes with zero runtime type dispatch.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Opcode {
    // Constants & Moves
    LoadFConst = 0,
    LoadOConst,
    MovF,
    MovO,

    // Scalar Unary (`dst = op(a)`)
    NegF,
    NotB,
    SinF,
    CosF,
    TanF,
    AsinF,
    AcosF,
    AtanF,
    SinhF,
    CoshF,
    TanhF,
    SqrtF,
    CbrtF,
    ExpF,
    LnF,
    Log2F,
    Log10F,
    AbsF,
    FloorF,
    CeilF,
    RoundF,
    SignumF,
    FractF,
    DegF,
    RadF,
    SeededRandF,
    FactorialF,

    // Scalar Binary (`dst = op(a, b)`)
    AddF,
    SubF,
    MulF,
    DivF,
    ModF,
    PowF,
    EqF,
    NeqF,
    LtF,
    GtF,
    LteF,
    GteF,
    AndB,
    OrB,
    MinF,
    MaxF,
    HypotF,
    StepF,
    Atan2F,
    SeededNoiseF,

    // Scalar Ternary (`dst = op(f[a], f[a+1], f[a+2])`)
    MulAddF,
    ClampF,
    LerpF,
    SelectF,
    SmoothstepF,

    // Vector Ops (`flags` = lane width 2, 3, or 4)
    NegV,
    AbsV,
    AddV,
    SubV,
    MulV,
    DivV,
    MinV,
    MaxV,
    ScaleV,
    DotV,
    CrossV3,
    LenV,
    NormV,
    DistV,
    SumV,

    // Control Flow
    Jump,
    JumpIfZero,
    JumpIfNonZero,
    Return,

    // Series & Curves
    /// `dst` = dest FReg, `a` = time FReg, `b` = `series_idx`, `flags` = component or `0xFF` for full vector.
    SampleSeries,
    /// `dst` = dest FReg, `a` = curve OReg (if `flags == 0`) or `o_consts` idx (if `flags == 1`), `b` = time FReg.
    CurveAt,
    /// `dst` = dest FReg, `a` = curve OReg (`flags == 0`) or `o_consts` idx (`flags == 1`), `b` = base FReg `[t, tau]`.
    CurveSmooth,

    // Typed Object / List / String Ops
    /// `dst` = OReg, `a` = base FReg, `b` = element count, `flags` = lane width (1..=4).
    MakeListF,
    /// `dst` = OReg, `a` = base OReg, `b` = element count, `flags` = 0 (Str) or 1 (Handle).
    MakeListO,
    /// `dst` = FReg, `a` = list OReg (or `o_consts` if `flags & 0x80 != 0`), `b` = index FReg, `flags & 0x7F` = width.
    IndexListF,
    /// `dst` = OReg, `a` = list OReg (or `o_consts` if `flags & 0x80 != 0`), `b` = index FReg.
    IndexListO,
    /// `dst` = FReg, `a` = list OReg (`flags == 0`) or `o_consts` (`flags == 1`).
    ListLen,
    /// `dst` = FReg, `a` = list OReg (`flags == 0`) or `o_consts` (`flags == 1`).
    SumList,
    StrConcat,
    StrEq,
    StrNeq,
    /// `dst` = OReg, `a` = `format_spec_idx`, `b` = `format_call_idx`.
    FormatStr,

    // Host Interaction
    /// `dst` = FReg, `a` = `host_read_idx`, `flags` = width (1..=4).
    HostReadF,
    /// `dst` = OReg, `a` = `host_read_idx`.
    HostReadO,
    /// `dst` = `host_write_idx`, `a` = src FReg, `flags` = width (1..=4).
    HostWriteF,
    /// `dst` = `host_write_idx`, `a` = src OReg.
    HostWriteO,
    /// `dst` = dest reg (F or O based on `ret_ty`), `a` = `host_call_idx`.
    HostCall,
}

/// Fixed 8-byte dual-rail register VM instruction.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Instr {
    pub(crate) op: Opcode,
    pub(crate) flags: u8,
    pub(crate) dst: u16,
    pub(crate) a: u16,
    pub(crate) b: u16,
}

const _: () = assert!(std::mem::size_of::<Instr>() == 8);

impl Instr {
    #[inline]
    pub(crate) const fn new(op: Opcode, flags: u8, dst: u16, a: u16, b: u16) -> Self {
        Self {
            op,
            flags,
            dst,
            a,
            b,
        }
    }
}

/// Object-rail register value.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum ObjVal {
    Str(Arc<str>),
    List(TypedList),
    Handle(u64),
    #[default]
    Empty,
}

/// Argument register binding for `FormatStr` or `HostCall`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ArgReg {
    pub(crate) reg: u16,
    pub(crate) ty: HirTy,
}

/// Compiled argument layout for a `FormatStr` instruction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FormatCall {
    pub(crate) args: Vec<ArgReg>,
}

/// Compiled descriptor for a `HostCall` instruction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HostCallDesc {
    pub(crate) name: String,
    pub(crate) args: Vec<ArgReg>,
    pub(crate) ret_ty: HirTy,
}

/// Location of a named parameter or state slot in the dual-rail register files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SlotLocation {
    pub(crate) name: String,
    pub(crate) ty: HirTy,
    /// Starting register index on F-rail (if `!ty.is_obj()`) or O-rail (if `ty.is_obj()`).
    pub(crate) reg: u16,
}

/// Self-contained compiled bytecode program for the 8-byte Dual-Rail Register VM.
#[derive(Clone, Debug)]
pub(crate) struct CompiledProgram {
    pub(crate) code: Vec<Instr>,
    pub(crate) f_consts: Vec<f64>,
    pub(crate) o_consts: Vec<ObjVal>,
    pub(crate) series: Vec<Arc<BakedSeries>>,
    pub(crate) host_reads: Vec<HostReadDesc>,
    pub(crate) host_writes: Vec<HostWriteDesc>,
    pub(crate) host_calls: Vec<HostCallDesc>,
    pub(crate) format_specs: Vec<FormatSpec>,
    pub(crate) format_calls: Vec<FormatCall>,
    pub(crate) f_reg_count: u16,
    pub(crate) o_reg_count: u16,
    pub(crate) param_slots: Vec<SlotLocation>,
    pub(crate) state_slots: Vec<SlotLocation>,
    pub(crate) output_slot: Option<u16>,
    pub(crate) output_ty: HirTy,
    pub(crate) supports_batch4: bool,
}

impl CompiledProgram {
    /// Look up a named state slot's register offset on the F-rail or O-rail.
    pub(crate) fn state_slot(&self, name: &str) -> Option<&SlotLocation> {
        self.state_slots.iter().find(|s| s.name == name)
    }

    /// Look up a named parameter slot's register offset.
    pub(crate) fn param_slot(&self, name: &str) -> Option<&SlotLocation> {
        self.param_slots.iter().find(|s| s.name == name)
    }
}
