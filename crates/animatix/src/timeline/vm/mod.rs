//! 8-Byte Dual-Rail Register VM: ISA, codegen, scalar/batch4/full executors, host trait, and AST cache.
#![allow(dead_code, missing_docs)] // Phase 3 will wire production consumers to this module.

#[doc(hidden)]
pub mod bench_support;
pub mod cache;
pub mod codegen;
pub mod exec_batch4;
pub mod exec_full;
pub mod exec_scalar;
pub mod host;
pub mod isa;

#[cfg(test)]
mod tests;

#[allow(unused_imports)]
pub use cache::CompiledProgramCache;
#[allow(unused_imports)]
pub use codegen::compile_hir_to_vm;
#[allow(unused_imports)]
pub use host::{NoopHost, VmHost};
#[allow(unused_imports)]
pub use isa::{CompiledProgram, Instr, ObjVal, Opcode, SlotLocation};
