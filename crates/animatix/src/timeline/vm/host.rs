//! Host property read/write and host-call bridge trait for the Dual-Rail Register VM.

use crate::timeline::compiler::{HirTy, HostReadDesc, HostWriteDesc};

use super::isa::{ArgReg, ObjVal};

/// Host interface for `always`-block property reads, property writes, and host calls.
pub(crate) trait VmHost {
    /// Read a numeric/vector/bool property into `dst` (slice length matches `desc.ty.f_width()`).
    fn read_f(&self, desc: &HostReadDesc, dst: &mut [f64]);

    /// Read an object-rail property (`Str`, `TypedList`, or `Handle`).
    fn read_o(&self, desc: &HostReadDesc) -> ObjVal;

    /// Write a numeric/vector/bool property from `src` (slice length matches `desc.ty.f_width()`).
    fn write_f(&mut self, desc: &HostWriteDesc, src: &[f64]);

    /// Write an object-rail property (`Str`, `TypedList`, or `Handle`).
    fn write_o(&mut self, desc: &HostWriteDesc, val: ObjVal);

    /// Invoke a host-provided function with access to both register rails.
    #[allow(clippy::too_many_arguments)]
    fn call_host(
        &mut self,
        _name: &str,
        _args: &[ArgReg],
        _f_regs: &[f64],
        _o_regs: &[ObjVal],
        _ret_ty: HirTy,
        dst_f: &mut [f64],
        dst_o: &mut ObjVal,
    ) {
        dst_f.fill(0.0);
        *dst_o = ObjVal::Empty;
    }
}

/// No-op host implementation for pure programs that use strings/lists/format
/// without external property reads or writes.
#[derive(Default)]
pub(crate) struct NoopHost;

impl VmHost for NoopHost {
    fn read_f(&self, _desc: &HostReadDesc, dst: &mut [f64]) {
        dst.fill(0.0);
    }

    fn read_o(&self, _desc: &HostReadDesc) -> ObjVal {
        ObjVal::Empty
    }

    fn write_f(&mut self, _desc: &HostWriteDesc, _src: &[f64]) {}

    fn write_o(&mut self, _desc: &HostWriteDesc, _val: ObjVal) {}
}
