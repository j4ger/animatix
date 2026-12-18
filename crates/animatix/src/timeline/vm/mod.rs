//! 8-Byte Dual-Rail Register VM: ISA, codegen, scalar/batch4/full executors, host trait, and AST cache.
#![allow(dead_code)] // Phase 3 will wire production consumers to this module.

#[doc(hidden)]
pub mod bench_support;
pub(crate) mod cache;
pub(crate) mod codegen;
pub(crate) mod exec_batch4;
pub(crate) mod exec_full;
pub(crate) mod exec_scalar;
pub(crate) mod host;
pub(crate) mod isa;

#[cfg(test)]
mod tests;

#[allow(unused_imports)]
pub(crate) use cache::CompiledProgramCache;
#[allow(unused_imports)]
pub(crate) use codegen::compile_hir_to_vm;
#[allow(unused_imports)]
pub(crate) use host::{NoopHost, VmHost};
#[allow(unused_imports)]
pub(crate) use isa::{CompiledProgram, Instr, ObjVal, Opcode, SlotLocation};
