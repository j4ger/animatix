//! Full dual-rail VM executor supporting `Str`, `TypedList`, `Format`,
//! control flow, and `VmHost` property reads/writes/calls.

use std::fmt::Write as _;
use std::sync::Arc;

use crate::timeline::compiler::{FormatPart, FormatSpec, HirTy, TypedList};

use super::exec_scalar::{curve_at_f64, curve_smooth_f64, exec_f_instr};
use super::host::VmHost;
use super::isa::{ArgReg, CompiledProgram, Instr, ObjVal, Opcode};

impl CompiledProgram {
    /// Execute a full dual-rail program with both F-rail (`f_regs`) and O-rail (`o_regs`)
    /// plus a [`VmHost`] for `always`-style property reads/writes and host calls.
    pub fn exec_full(&self, f_regs: &mut [f64], o_regs: &mut [ObjVal], host: &mut dyn VmHost) {
        self.init_f_consts(f_regs);
        let code = &self.code;
        let len = code.len();
        let mut pc = 0usize;
        while pc < len {
            let instr = code[pc];
            pc += 1;
            match instr.op {
                Opcode::Jump => pc = instr.dst as usize,
                Opcode::JumpIfZero => {
                    if f_regs[instr.a as usize] == 0.0 {
                        pc = instr.dst as usize;
                    }
                },
                Opcode::JumpIfNonZero => {
                    if f_regs[instr.a as usize] != 0.0 {
                        pc = instr.dst as usize;
                    }
                },
                Opcode::Return => break,
                Opcode::LoadOConst => {
                    o_regs[instr.dst as usize] = self.o_consts[instr.a as usize].clone();
                },
                Opcode::MovO => o_regs[instr.dst as usize] = o_regs[instr.a as usize].clone(),
                Opcode::CurveAt if instr.flags == 0 => {
                    if let ObjVal::List(TypedList::Scalar(pts)) = &o_regs[instr.a as usize] {
                        f_regs[instr.dst as usize] = curve_at_f64(pts, f_regs[instr.b as usize]);
                    } else {
                        f_regs[instr.dst as usize] = f64::NAN;
                    }
                },
                Opcode::CurveSmooth if instr.flags == 0 => {
                    if let ObjVal::List(TypedList::Scalar(pts)) = &o_regs[instr.a as usize] {
                        let b = instr.b as usize;
                        f_regs[instr.dst as usize] =
                            curve_smooth_f64(pts, f_regs[b], f_regs[b + 1]);
                    } else {
                        f_regs[instr.dst as usize] = f64::NAN;
                    }
                },
                Opcode::MakeListF
                | Opcode::MakeListO
                | Opcode::IndexListF
                | Opcode::IndexListO
                | Opcode::ListLen
                | Opcode::SumList
                | Opcode::ListMin
                | Opcode::ListMax => exec_list_op(self, instr, f_regs, o_regs),
                Opcode::StrConcat
                | Opcode::StrEq
                | Opcode::StrNeq
                | Opcode::FormatStr
                | Opcode::HostReadF
                | Opcode::HostReadO
                | Opcode::HostWriteF
                | Opcode::HostWriteO
                | Opcode::HostCall => exec_str_and_host_op(self, instr, f_regs, o_regs, host),
                _ => exec_f_instr(self, instr, f_regs),
            }
        }
    }
}

#[inline]
fn checked_vm_index(raw: f64, len: usize) -> Option<usize> {
    if raw.is_finite() && raw >= 0.0 && raw.fract() == 0.0 && raw < (len as f64) {
        let idx = raw as usize;
        (idx < len).then_some(idx)
    } else {
        None
    }
}

fn exec_list_op(prog: &CompiledProgram, instr: Instr, f: &mut [f64], o: &mut [ObjVal]) {
    let d = instr.dst as usize;
    let a = instr.a as usize;
    let b = instr.b as usize;
    match instr.op {
        Opcode::MakeListF => {
            let count = b;
            let list = match instr.flags {
                1 => {
                    let mut v = Vec::with_capacity(count);
                    for i in 0..count {
                        v.push(f[a + i]);
                    }
                    TypedList::Scalar(Arc::from(v))
                },
                2 => {
                    let mut v = Vec::with_capacity(count);
                    for i in 0..count {
                        let base = a + i * 2;
                        v.push([f[base], f[base + 1]]);
                    }
                    TypedList::Vec2(Arc::from(v))
                },
                3 => {
                    let mut v = Vec::with_capacity(count);
                    for i in 0..count {
                        let base = a + i * 3;
                        v.push([f[base], f[base + 1], f[base + 2]]);
                    }
                    TypedList::Vec3(Arc::from(v))
                },
                4 => {
                    let mut v = Vec::with_capacity(count);
                    for i in 0..count {
                        let base = a + i * 4;
                        v.push([f[base], f[base + 1], f[base + 2], f[base + 3]]);
                    }
                    TypedList::Vec4(Arc::from(v))
                },
                _ => TypedList::Scalar(Arc::from([])),
            };
            o[d] = ObjVal::List(list);
        },
        Opcode::MakeListO => {
            let count = b;
            let list = if instr.flags == 0 {
                let mut v = Vec::with_capacity(count);
                for i in 0..count {
                    if let ObjVal::Str(s) = &o[a + i] {
                        v.push(Arc::clone(s));
                    } else {
                        v.push(Arc::from(""));
                    }
                }
                TypedList::Str(Arc::from(v))
            } else {
                let mut v = Vec::with_capacity(count);
                for i in 0..count {
                    if let ObjVal::Handle(h) = &o[a + i] {
                        v.push(*h);
                    } else {
                        v.push(0);
                    }
                }
                TypedList::Handle(Arc::from(v))
            };
            o[d] = ObjVal::List(list);
        },
        Opcode::IndexListF => {
            let src = if instr.flags & 0x80 != 0 {
                &prog.o_consts[a]
            } else {
                &o[a]
            };
            let raw_idx = f[b];
            if let ObjVal::List(list) = src {
                match list {
                    TypedList::Scalar(xs) => {
                        f[d] = checked_vm_index(raw_idx, xs.len())
                            .map(|idx| xs[idx])
                            .unwrap_or(f64::NAN);
                    },
                    TypedList::Vec2(xs) => {
                        let v = checked_vm_index(raw_idx, xs.len())
                            .map(|idx| xs[idx])
                            .unwrap_or([f64::NAN; 2]);
                        f[d] = v[0];
                        f[d + 1] = v[1];
                    },
                    TypedList::Vec3(xs) => {
                        let v = checked_vm_index(raw_idx, xs.len())
                            .map(|idx| xs[idx])
                            .unwrap_or([f64::NAN; 3]);
                        f[d] = v[0];
                        f[d + 1] = v[1];
                        f[d + 2] = v[2];
                    },
                    TypedList::Vec4(xs) => {
                        let v = checked_vm_index(raw_idx, xs.len())
                            .map(|idx| xs[idx])
                            .unwrap_or([f64::NAN; 4]);
                        f[d] = v[0];
                        f[d + 1] = v[1];
                        f[d + 2] = v[2];
                        f[d + 3] = v[3];
                    },
                    _ => {},
                }
            }
        },
        Opcode::IndexListO => {
            let src = if instr.flags & 0x80 != 0 {
                &prog.o_consts[a]
            } else {
                &o[a]
            };
            let raw_idx = f[b];
            o[d] = match src {
                ObjVal::List(TypedList::Str(xs)) => checked_vm_index(raw_idx, xs.len())
                    .map(|idx| ObjVal::Str(Arc::clone(&xs[idx])))
                    .unwrap_or(ObjVal::Empty),
                ObjVal::List(TypedList::Handle(xs)) => checked_vm_index(raw_idx, xs.len())
                    .map(|idx| ObjVal::Handle(xs[idx]))
                    .unwrap_or(ObjVal::Empty),
                _ => ObjVal::Empty,
            };
        },
        Opcode::ListLen => {
            let src = if instr.flags == 1 {
                &prog.o_consts[a]
            } else {
                &o[a]
            };
            f[d] = match src {
                ObjVal::List(l) => l.len() as f64,
                _ => 0.0,
            };
        },
        Opcode::SumList => {
            let src = if instr.flags == 1 {
                &prog.o_consts[a]
            } else {
                &o[a]
            };
            f[d] = match src {
                ObjVal::List(l) => l.sum_scalar().unwrap_or(0.0),
                _ => 0.0,
            };
        },
        Opcode::ListMin => {
            let src = if instr.flags == 1 {
                &prog.o_consts[a]
            } else {
                &o[a]
            };
            f[d] = match src {
                ObjVal::List(l) => l.min_scalar().unwrap_or(f64::NAN),
                _ => f64::NAN,
            };
        },
        Opcode::ListMax => {
            let src = if instr.flags == 1 {
                &prog.o_consts[a]
            } else {
                &o[a]
            };
            f[d] = match src {
                ObjVal::List(l) => l.max_scalar().unwrap_or(f64::NAN),
                _ => f64::NAN,
            };
        },
        _ => {},
    }
}

fn exec_str_and_host_op(
    prog: &CompiledProgram,
    instr: Instr,
    f: &mut [f64],
    o: &mut [ObjVal],
    host: &mut dyn VmHost,
) {
    let d = instr.dst as usize;
    let a = instr.a as usize;
    let b = instr.b as usize;
    match instr.op {
        Opcode::StrConcat => {
            let lhs = match &o[a] {
                ObjVal::Str(s) => s.as_ref(),
                _ => "",
            };
            let rhs = match &o[b] {
                ObjVal::Str(s) => s.as_ref(),
                _ => "",
            };
            let mut s = String::with_capacity(lhs.len() + rhs.len());
            s.push_str(lhs);
            s.push_str(rhs);
            o[d] = ObjVal::Str(Arc::from(s));
        },
        Opcode::StrEq => f[d] = if o[a] == o[b] { 1.0 } else { 0.0 },
        Opcode::StrNeq => f[d] = if o[a] != o[b] { 1.0 } else { 0.0 },
        Opcode::FormatStr => {
            let spec = &prog.format_specs[a];
            let call = &prog.format_calls[b];
            o[d] = ObjVal::Str(Arc::from(eval_format_spec(spec, &call.args, f, o)));
        },
        Opcode::HostReadF => {
            let desc = &prog.host_reads[a];
            let w = (instr.flags as usize).max(1);
            host.read_f(desc, &mut f[d..d + w]);
        },
        Opcode::HostReadO => {
            let desc = &prog.host_reads[a];
            o[d] = host.read_o(desc);
        },
        Opcode::HostWriteF => {
            let desc = &prog.host_writes[d];
            let w = (instr.flags as usize).max(1);
            host.write_f(desc, &f[a..a + w]);
        },
        Opcode::HostWriteO => {
            let desc = &prog.host_writes[d];
            host.write_o(desc, o[a].clone());
        },
        Opcode::HostCall => {
            let desc = &prog.host_calls[a];
            let mut dst_f = [0.0; 4];
            let mut dst_o = ObjVal::Empty;
            let w = desc.ret_ty.f_width() as usize;
            host.call_host(&desc.name, &desc.args, f, o, desc.ret_ty, &mut dst_f[..w], &mut dst_o);
            if desc.ret_ty.is_obj() {
                o[d] = dst_o;
            } else if w > 0 {
                f[d..d + w].copy_from_slice(&dst_f[..w]);
            }
        },
        _ => {},
    }
}

fn eval_format_spec(spec: &FormatSpec, args: &[ArgReg], f: &[f64], o: &[ObjVal]) -> String {
    let estimated: usize = spec
        .parts
        .iter()
        .map(|part| match part {
            FormatPart::Literal(lit) => lit.len(),
            FormatPart::Arg { spec, .. } => usize::from(spec.width).max(12),
        })
        .sum();
    let mut out = String::with_capacity(estimated.max(16));
    for part in &spec.parts {
        match part {
            FormatPart::Literal(lit) => out.push_str(lit),
            FormatPart::Arg { arg_idx, ty, spec } => {
                let Some(arg) = args.get(*arg_idx as usize) else {
                    continue;
                };
                let r = arg.reg as usize;
                match ty {
                    HirTy::Unit => out.push_str("()"),
                    HirTy::Scalar => {
                        animatix_core::format::write_formatted_num(&mut out, f[r], *spec);
                    },
                    HirTy::Bool => out.push_str(if f[r] != 0.0 { "true" } else { "false" }),
                    HirTy::Vec2 => {
                        let _ = write!(out, "({}, {})", f[r], f[r + 1]);
                    },
                    HirTy::Vec3 => {
                        let _ = write!(out, "({}, {}, {})", f[r], f[r + 1], f[r + 2]);
                    },
                    HirTy::Vec4 => {
                        let _ = write!(out, "({}, {}, {}, {})", f[r], f[r + 1], f[r + 2], f[r + 3]);
                    },
                    HirTy::Str => {
                        if let ObjVal::Str(s) = &o[r] {
                            animatix_core::format::write_formatted_str(&mut out, s, *spec);
                        }
                    },
                    HirTy::Handle => {
                        if let ObjVal::Handle(h) = &o[r] {
                            let _ = write!(out, "<Handle({h})>");
                        }
                    },
                    HirTy::ListScalar
                    | HirTy::ListVec2
                    | HirTy::ListVec3
                    | HirTy::ListVec4
                    | HirTy::ListStr
                    | HirTy::ListHandle => {
                        if let ObjVal::List(list) = &o[r] {
                            let _ = write!(out, "{list:?}");
                        }
                    },
                }
            },
        }
    }
    out
}
