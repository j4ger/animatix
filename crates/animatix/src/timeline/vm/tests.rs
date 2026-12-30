//! Comprehensive unit tests for the Typed Arena HIR compiler and 8-Byte Dual-Rail Register VM.

use std::collections::HashMap;
use std::sync::Arc;

use animatix_core::property::descriptor_id;
use animatix_syntax::ast::{
    AssignOp, BinaryOp, CallArgument, Expr, LoopPattern, Span, Stmt, TargetSegment, UnaryOp,
};
use animatix_syntax::typing::Type as SyntaxType;
use smallvec::SmallVec;

use crate::timeline::compiler::{
    CompileContext, HirConst, HirTy, HostReadDesc, HostWriteDesc, TypedList, UserFnDef,
    compile_evolve_step, compile_expr, compile_modifier_block, compile_scalar_fn,
    eval_const_if_pure,
};
use crate::timeline::evolve::{BakedData, BakedSeries};

use super::cache::CompiledProgramCache;
use super::host::{NoopHost, VmHost};
use super::isa::{Instr, ObjVal, Opcode};

fn num(v: f64) -> Expr {
    Expr::Num(v)
}

fn ident(s: &str) -> Expr {
    Expr::Ident(s.to_string())
}

fn bin(l: Expr, op: BinaryOp, r: Expr) -> Expr {
    Expr::Binary(Box::new(l), op, Box::new(r))
}

fn call(name: &str, args: Vec<Expr>) -> Expr {
    Expr::call(name, args)
}

fn let_stmt(name: &str, value: Expr) -> Stmt {
    Stmt::LetDecl {
        is_pub: false,
        name: name.to_string(),
        value,
        span: None,
    }
}

fn assign_var(name: &str, op: AssignOp, value: Expr) -> Stmt {
    Stmt::Assignment {
        target: Vec::new(),
        property: name.to_string(),
        op,
        value,
        modifiers: Vec::new(),
        easing: None,
        value_span: None,
        span: None,
    }
}

fn assign_prop(actor: &str, prop: &str, op: AssignOp, value: Expr) -> Stmt {
    Stmt::Assignment {
        target: vec![TargetSegment::Static(actor.to_string())],
        property: prop.to_string(),
        op,
        value,
        modifiers: Vec::new(),
        easing: None,
        value_span: None,
        span: None,
    }
}

fn assert_bits_eq(a: f64, b: f64, label: &str) {
    if a.is_nan() && b.is_nan() {
        return;
    }
    assert_eq!(
        a.to_bits(),
        b.to_bits(),
        "{label}: scalar={a} ({:#x}) != batch4={b} ({:#x})",
        a.to_bits(),
        b.to_bits()
    );
}

#[test]
fn instr_size_is_strictly_8_bytes() {
    assert_eq!(std::mem::size_of::<Instr>(), 8);
    assert_eq!(std::mem::size_of::<Opcode>(), 1);
}

#[test]
fn hir_ty_helpers_and_syntax_conversion() {
    assert_eq!(HirTy::Unit.f_width(), 0);
    assert_eq!(HirTy::Scalar.f_width(), 1);
    assert_eq!(HirTy::Bool.f_width(), 1);
    assert_eq!(HirTy::Vec2.f_width(), 2);
    assert_eq!(HirTy::Vec3.f_width(), 3);
    assert_eq!(HirTy::Vec4.f_width(), 4);
    assert_eq!(HirTy::Str.f_width(), 0);
    assert!(HirTy::Str.is_obj());
    assert!(HirTy::ListScalar.is_obj());
    assert!(HirTy::Handle.is_obj());
    assert!(!HirTy::Vec3.is_obj());

    assert_eq!(HirTy::from_syntax_type(&SyntaxType::Num), Some(HirTy::Scalar));
    assert_eq!(HirTy::from_syntax_type(&SyntaxType::Color), Some(HirTy::Vec4));
    assert_eq!(
        HirTy::from_syntax_type(&SyntaxType::List(Box::new(SyntaxType::Vec2))),
        Some(HirTy::ListVec2)
    );
    assert_eq!(HirTy::from_syntax_type(&SyntaxType::Any), None);
    assert_eq!(HirTy::from_syntax_type(&SyntaxType::Error), None);
}

#[test]
fn scalar_vec_bool_str_and_typed_list_execution() {
    // Scalar + Bool
    let ctx = CompileContext::default().with_param("x", HirTy::Scalar);
    let expr = Expr::Conditional(
        Box::new(bin(ident("x"), BinaryOp::Gt, num(0.0))),
        Box::new(bin(ident("x"), BinaryOp::Mul, num(2.0))),
        Box::new(Expr::Unary(UnaryOp::Neg, Box::new(ident("x")))),
    );
    let prog = compile_expr(&expr, &ctx).expect("compile scalar/bool");
    assert!(prog.supports_batch4);
    let mut scratch = SmallVec::new();
    assert_eq!(prog.eval_scalar_1(3.5, &mut scratch), 7.0);
    assert_eq!(prog.eval_scalar_1(-4.0, &mut scratch), 4.0);

    // Vec2, Vec3, Vec4
    let ctx2 = CompileContext::default()
        .with_param("x", HirTy::Scalar)
        .with_param("y", HirTy::Scalar);
    let v2 = bin(Expr::Tuple(vec![ident("x"), ident("y")]), BinaryOp::Mul, num(3.0));
    let prog_v2 = compile_expr(&v2, &ctx2).expect("compile vec2");
    assert_eq!(prog_v2.output_ty, HirTy::Vec2);
    assert_eq!(prog_v2.eval_vec2_2(2.0, -5.0, &mut scratch), [6.0, -15.0]);

    let v3 = call(
        "cross",
        vec![
            Expr::Tuple(vec![num(1.0), num(0.0), num(0.0)]),
            Expr::Tuple(vec![num(0.0), ident("x"), ident("y")]),
        ],
    );
    let prog_v3 = compile_expr(&v3, &ctx2).expect("compile vec3");
    assert_eq!(prog_v3.output_ty, HirTy::Vec3);
    assert_eq!(prog_v3.eval_vec3_2(2.0, 3.0, &mut scratch), [0.0, -3.0, 2.0]);

    let v4 = Expr::Tuple(vec![ident("x"), ident("y"), num(0.5), num(1.0)]);
    let prog_v4 = compile_expr(&v4, &ctx2).expect("compile vec4");
    assert_eq!(prog_v4.output_ty, HirTy::Vec4);
    let mut f_regs = vec![0.0; prog_v4.f_reg_count as usize];
    f_regs[prog_v4.param_slots[0].reg as usize] = 0.25;
    f_regs[prog_v4.param_slots[1].reg as usize] = 0.75;
    prog_v4.exec_slots(&mut f_regs);
    let out = prog_v4.output_slot.unwrap() as usize;
    assert_eq!(&f_regs[out..out + 4], &[0.25, 0.75, 0.5, 1.0]);

    // Str concatenation
    let str_expr = bin(Expr::Str("hello ".into()), BinaryOp::Add, Expr::Str("vm".into()));
    let prog_str = compile_expr(&str_expr, &CompileContext::default()).expect("compile str");
    let mut f = vec![0.0; prog_str.f_reg_count as usize];
    let mut o = vec![ObjVal::Empty; prog_str.o_reg_count as usize];
    prog_str.exec_full(&mut f, &mut o, &mut NoopHost);
    assert_eq!(o[prog_str.output_slot.unwrap() as usize], ObjVal::Str(Arc::from("hello vm")));

    // TypedList: ListScalar & ListVec2
    let list_s = Expr::List(vec![
        ident("x"),
        num(10.0),
        bin(ident("x"), BinaryOp::Add, num(1.0)),
    ]);
    let prog_ls = compile_expr(&list_s, &ctx).expect("compile ListScalar");
    let mut f = vec![0.0; prog_ls.f_reg_count as usize];
    let mut o = vec![ObjVal::Empty; prog_ls.o_reg_count as usize];
    f[prog_ls.param_slots[0].reg as usize] = 5.0;
    prog_ls.exec_full(&mut f, &mut o, &mut NoopHost);
    assert_eq!(
        o[prog_ls.output_slot.unwrap() as usize],
        ObjVal::List(TypedList::Scalar(Arc::from([5.0, 10.0, 6.0])))
    );

    let list_v2 = Expr::List(vec![
        Expr::Tuple(vec![ident("x"), num(1.0)]),
        Expr::Tuple(vec![num(2.0), ident("x")]),
    ]);
    let idx_v2 = Expr::Index(Box::new(list_v2), Box::new(num(1.0)));
    let prog_lv2 = compile_expr(&idx_v2, &ctx).expect("compile ListVec2 index");
    let mut f = vec![0.0; prog_lv2.f_reg_count as usize];
    let mut o = vec![ObjVal::Empty; prog_lv2.o_reg_count as usize];
    f[prog_lv2.param_slots[0].reg as usize] = 9.0;
    prog_lv2.exec_full(&mut f, &mut o, &mut NoopHost);
    let out = prog_lv2.output_slot.unwrap() as usize;
    assert_eq!(&f[out..out + 2], &[2.0, 9.0]);
}

#[test]
fn function_inlining_fourier_unrolling_fma_cse_and_dead_branch_pruning() {
    // User function: fn harmonic(x: Scalar, k: Scalar) -> Scalar { sin(k * x) / k }
    let harmonic = UserFnDef {
        name: "harmonic".to_string(),
        params: vec![("x".into(), HirTy::Scalar), ("k".into(), HirTy::Scalar)],
        ret_ty: HirTy::Scalar,
        body: Vec::new(),
        tail: Some(bin(
            call("sin", vec![bin(ident("k"), BinaryOp::Mul, ident("x"))]),
            BinaryOp::Div,
            ident("k"),
        )),
    };

    // 12-term Fourier square-wave sum in a static `for` loop + dead `if false` branch.
    let body = vec![
        let_stmt("acc", num(0.0)),
        Stmt::ForLoop {
            var: LoopPattern::Single("n".into()),
            index_var: None,
            iterable: call("range", vec![num(1.0), num(24.0), num(2.0)]),
            body: vec![assign_var(
                "acc",
                AssignOp::AddAssign,
                call("harmonic", vec![ident("x"), ident("n")]),
            )],
            modifiers: Vec::new(),
            span: None,
        },
        Stmt::Conditional {
            condition: bin(num(1.0), BinaryOp::Gt, num(2.0)),
            then_branch: vec![assign_var("acc", AssignOp::Set, num(-999.0))],
            else_branch: None,
            span: None,
        },
    ];

    let ctx = CompileContext::default().with_fn(harmonic);
    let prog = compile_scalar_fn(&[("x", HirTy::Scalar)], &body, Some(&ident("acc")), &ctx)
        .expect("compile 12-term Fourier");

    // Loop unrolled + function inlined + dead branch pruned => jump-free and batch4-capable!
    assert!(prog.supports_batch4, "unrolled Fourier should be batch4-capable");
    assert!(
        !prog.code.iter().any(|i| matches!(i.op, Opcode::Jump | Opcode::JumpIfZero)),
        "expected zero jumps after unrolling and dead-branch pruning"
    );

    let x = 0.7;
    let mut expected = 0.0;
    for k in (1..24).step_by(2) {
        let kf = k as f64;
        expected += (kf * x).sin() / kf;
    }
    let mut scratch = SmallVec::new();
    let got = prog.eval_scalar_1(x, &mut scratch);
    assert!((got - expected).abs() < 1e-12, "got={got} expected={expected}");

    // FMA fusion (`a * b + c -> MulAddF`) and CSE (`sin(x) * sin(x) + sin(x)`).
    let fma_cse_expr = bin(
        bin(call("sin", vec![ident("x")]), BinaryOp::Mul, call("sin", vec![ident("x")])),
        BinaryOp::Add,
        call("sin", vec![ident("x")]),
    );
    let fma_prog =
        compile_expr(&fma_cse_expr, &CompileContext::default().with_param("x", HirTy::Scalar))
            .expect("compile fma+cse");
    assert!(
        fma_prog.code.iter().any(|i| i.op == Opcode::MulAddF),
        "expected FMA MulAddF fusion"
    );
    let sin_count = fma_prog.code.iter().filter(|i| i.op == Opcode::SinF).count();
    assert_eq!(sin_count, 1, "CSE should emit SinF exactly once");
    let s = x.sin();
    assert_bits_eq(fma_prog.eval_scalar_1(x, &mut scratch), s * s + s, "fma+cse");

    // Pure constant folding entry point.
    let const_expr = bin(
        call("pow", vec![num(3.0), num(2.0)]),
        BinaryOp::Add,
        call("pow", vec![num(16.0), num(0.5)]),
    );
    assert_eq!(
        eval_const_if_pure(&const_expr, &CompileContext::default()),
        Some(HirConst::Scalar(13.0))
    );
}

#[test]
fn exec_scalar_vs_batch4_bit_exact_parity() {
    let curve_pts = TypedList::Scalar(Arc::from([0.0, 0.0, 1.0, 2.0, 2.0, 1.0, 3.0, 0.0]));
    let series = Arc::new(BakedSeries {
        start_s: 0.0,
        end_s: 2.0,
        sample_rate_hz: 1.0,
        data: BakedData::Number(Arc::from([10.0, 20.0, 5.0])),
    });
    let ctx = CompileContext::default()
        .with_param("x", HirTy::Scalar)
        .with_param("y", HirTy::Scalar)
        .with_const("my_curve", HirConst::List(curve_pts))
        .with_series("sig", series);

    // 1D expression with Select, Clamp, CurveAt, CurveSmooth, BakedSeries, SeededRand, SeededNoise.
    let expr_1d = bin(
        Expr::Conditional(
            Box::new(bin(ident("x"), BinaryOp::Lt, num(1.5))),
            Box::new(call("curve_at", vec![ident("my_curve"), ident("x")])),
            Box::new(call("curve_smooth", vec![ident("my_curve"), ident("x"), num(0.25)])),
        ),
        BinaryOp::Add,
        bin(
            call("clamp", vec![ident("x"), num(0.2), num(2.5)]),
            BinaryOp::Add,
            bin(
                call("sig", vec![ident("x")]),
                BinaryOp::Add,
                call("seeded_noise", vec![num(42.0), ident("x")]),
            ),
        ),
    );
    let prog_1d = compile_expr(&expr_1d, &ctx).expect("compile 1d parity");
    assert!(prog_1d.supports_batch4);

    let xs = [-0.5, 0.75, 1.8, 3.2];
    let mut s_scratch = SmallVec::new();
    let mut b_scratch = SmallVec::new();
    let batch = prog_1d.eval_1_batch4(xs, &mut b_scratch);
    for i in 0..4 {
        let single = prog_1d.eval_scalar_1(xs[i], &mut s_scratch);
        assert_bits_eq(single, batch[i], &format!("1d lane {i}"));
    }

    // 2D scalar expression.
    let expr_2d = bin(
        call("hypot", vec![ident("x"), ident("y")]),
        BinaryOp::Mul,
        call("atan2", vec![ident("y"), ident("x")]),
    );
    let prog_2d = compile_expr(&expr_2d, &ctx).expect("compile 2d parity");
    assert!(prog_2d.supports_batch4);
    let ys = [1.25, -0.5, 2.0, 0.0];
    let batch2 = prog_2d.eval_2_batch4(xs, ys, &mut b_scratch);
    for i in 0..4 {
        let single = prog_2d.eval_scalar_2(xs[i], ys[i], &mut s_scratch);
        assert_bits_eq(single, batch2[i], &format!("2d lane {i}"));
    }

    // Vec2 2-param expression with vector ops + Select.
    let expr_v2 = Expr::Conditional(
        Box::new(bin(ident("x"), BinaryOp::Gte, num(0.0))),
        Box::new(call("normalize", vec![Expr::Tuple(vec![ident("x"), ident("y")])])),
        Box::new(bin(
            Expr::Tuple(vec![ident("x"), ident("y")]),
            BinaryOp::Add,
            Expr::Tuple(vec![num(1.0), num(-1.0)]),
        )),
    );
    let prog_v2 = compile_expr(&expr_v2, &ctx).expect("compile vec2 parity");
    assert!(prog_v2.supports_batch4);
    let batch_v2 = prog_v2.eval_vec2_2_batch4(xs, ys, &mut b_scratch);
    for i in 0..4 {
        let single = prog_v2.eval_vec2_2(xs[i], ys[i], &mut s_scratch);
        assert_bits_eq(single[0], batch_v2[i][0], &format!("vec2 lane {i}.x"));
        assert_bits_eq(single[1], batch_v2[i][1], &format!("vec2 lane {i}.y"));
    }
}

#[test]
fn stateful_evolve_step_loop_with_if_else() {
    // Bouncing ball step:
    //   v += -9.8 * dt
    //   y += v * dt
    //   if y < 0.0 { y = 0.0; v = -v * 0.8 }
    let body = vec![
        assign_var("v", AssignOp::AddAssign, bin(num(-9.8), BinaryOp::Mul, ident("dt"))),
        assign_var("y", AssignOp::AddAssign, bin(ident("v"), BinaryOp::Mul, ident("dt"))),
        Stmt::Conditional {
            condition: bin(ident("y"), BinaryOp::Lt, num(0.0)),
            then_branch: vec![
                assign_var("y", AssignOp::Set, num(0.0)),
                assign_var(
                    "v",
                    AssignOp::Set,
                    bin(Expr::Unary(UnaryOp::Neg, Box::new(ident("v"))), BinaryOp::Mul, num(0.8)),
                ),
            ],
            else_branch: None,
            span: None,
        },
    ];

    let prog = compile_evolve_step(
        &[
            ("y", HirTy::Scalar),
            ("v", HirTy::Scalar),
            ("dt", HirTy::Scalar),
        ],
        &body,
        &CompileContext::default(),
    )
    .expect("compile evolve step");

    let y_reg = prog.state_slot("y").unwrap().reg as usize;
    let v_reg = prog.state_slot("v").unwrap().reg as usize;
    let dt_reg = prog.state_slot("dt").unwrap().reg as usize;

    let mut f_regs = vec![0.0; prog.f_reg_count as usize];
    f_regs[y_reg] = 1.0;
    f_regs[v_reg] = 0.0;
    f_regs[dt_reg] = 0.05;

    let mut ref_y = 1.0_f64;
    let mut ref_v = 0.0_f64;
    let dt = 0.05_f64;
    for _ in 0..40 {
        prog.exec_slots(&mut f_regs);
        ref_v += -9.8 * dt;
        ref_y += ref_v * dt;
        if ref_y < 0.0 {
            ref_y = 0.0;
            ref_v = -ref_v * 0.8;
        }
        assert!((f_regs[y_reg] - ref_y).abs() < 1e-12);
        assert!((f_regs[v_reg] - ref_v).abs() < 1e-12);
    }
}

struct MockHost {
    f_props: HashMap<(String, String), Vec<f64>>,
    o_props: HashMap<(String, String), ObjVal>,
    written_ids: Vec<Option<animatix_core::property::PropertyId>>,
}

impl VmHost for MockHost {
    fn read_f(&self, desc: &HostReadDesc, dst: &mut [f64]) {
        if let Some(vals) = self.f_props.get(&(desc.target.clone(), desc.property.clone())) {
            dst.copy_from_slice(&vals[..dst.len()]);
        }
    }

    fn read_o(&self, desc: &HostReadDesc) -> ObjVal {
        self.o_props
            .get(&(desc.target.clone(), desc.property.clone()))
            .cloned()
            .unwrap_or(ObjVal::Empty)
    }

    fn write_f(&mut self, desc: &HostWriteDesc, src: &[f64]) {
        self.written_ids.push(desc.property_id);
        self.f_props.insert((desc.target.clone(), desc.property.clone()), src.to_vec());
    }

    fn write_o(&mut self, desc: &HostWriteDesc, val: ObjVal) {
        self.written_ids.push(desc.property_id);
        self.o_props.insert((desc.target.clone(), desc.property.clone()), val);
    }
}

#[test]
fn always_host_read_write_and_typed_format() {
    // always {
    //   let px = dot.x + t * 2.0
    //   dot.opacity = clamp(px / 10.0, 0.0, 1.0)
    //   label.text = format("x={:.2f}, ok={}", px, px > 5.0)
    // }
    let body = vec![
        let_stmt(
            "px",
            bin(
                Expr::Path(vec!["dot".into(), "x".into()]),
                BinaryOp::Add,
                bin(ident("t"), BinaryOp::Mul, num(2.0)),
            ),
        ),
        assign_prop(
            "dot",
            "opacity",
            AssignOp::Set,
            call(
                "clamp",
                vec![
                    bin(ident("px"), BinaryOp::Div, num(10.0)),
                    num(0.0),
                    num(1.0),
                ],
            ),
        ),
        assign_prop(
            "label",
            "text",
            AssignOp::Set,
            Expr::Call(
                Box::new(ident("format")),
                vec![
                    CallArgument::positional(Expr::Str("x={:.2f}, ok={}".into())),
                    CallArgument::positional(ident("px")),
                    CallArgument::positional(bin(ident("px"), BinaryOp::Gt, num(5.0))),
                ],
            ),
        ),
    ];

    let ctx = CompileContext::default().with_param("t", HirTy::Scalar).with_host_prop(
        "dot",
        "x",
        HirTy::Scalar,
    );
    let prog = compile_modifier_block(&body, &ctx).expect("compile always modifier");
    assert!(!prog.supports_batch4);

    let mut host = MockHost {
        f_props: HashMap::from([(("dot".into(), "x".into()), vec![3.5])]),
        o_props: HashMap::new(),
        written_ids: Vec::new(),
    };
    let mut f_regs = vec![0.0; prog.f_reg_count as usize];
    let mut o_regs = vec![ObjVal::Empty; prog.o_reg_count as usize];
    f_regs[prog.param_slot("t").unwrap().reg as usize] = 1.25;
    prog.exec_full(&mut f_regs, &mut o_regs, &mut host);

    assert_eq!(host.f_props.get(&("dot".into(), "opacity".into())), Some(&vec![0.6]));
    assert_eq!(
        host.o_props.get(&("label".into(), "text".into())),
        Some(&ObjVal::Str(Arc::from("x=6.00, ok=true")))
    );
    assert_eq!(host.written_ids, vec![descriptor_id("opacity"), descriptor_id("text")]);
}

#[test]
fn compiled_program_cache_reuses_across_span_and_comment_changes() {
    let mut cache = CompiledProgramCache::default();
    let ctx = CompileContext::default().with_param("t", HirTy::Scalar);

    let body1 = vec![assign_prop("dot", "opacity", AssignOp::Set, ident("t"))];
    let mut body2 = vec![
        Stmt::Comment("moved down 10 lines".into(), None),
        assign_prop("dot", "opacity", AssignOp::Set, ident("t")),
    ];
    if let Stmt::Assignment { span, .. } = &mut body2[1] {
        *span = Some(Span {
            file: None,
            start_line: 42,
            start_col: 4,
            end_line: 42,
            end_col: 20,
        });
    }

    let mut compiles = 0usize;
    let p1 = cache
        .get_or_compile(&body1, |b| {
            compiles += 1;
            compile_modifier_block(b, &ctx)
        })
        .unwrap();
    let p2 = cache
        .get_or_compile(&body2, |b| {
            compiles += 1;
            compile_modifier_block(b, &ctx)
        })
        .unwrap();

    assert_eq!(compiles, 1);
    assert_eq!(cache.len(), 1);
    assert!(Arc::ptr_eq(&p1, &p2));
}

#[test]
fn vm_list_indexing_rejects_fractional_negative_nan_and_oob_indices() {
    let ctx = CompileContext::default().with_param("idx", HirTy::Scalar);
    let list_expr = Expr::List(vec![Expr::Num(10.0), Expr::Num(20.0), Expr::Num(30.0)]);
    let str_list_expr = Expr::List(vec![Expr::Str("a".into()), Expr::Str("b".into())]);
    let body = vec![
        assign_prop(
            "dot",
            "opacity",
            AssignOp::Set,
            Expr::Index(Box::new(list_expr), Box::new(ident("idx"))),
        ),
        assign_prop(
            "label",
            "text",
            AssignOp::Set,
            Expr::Index(Box::new(str_list_expr), Box::new(ident("idx"))),
        ),
    ];
    let prog = compile_modifier_block(&body, &ctx).expect("compile list index block");
    let idx_reg = prog.param_slot("idx").unwrap().reg as usize;

    let eval_at = |raw_idx: f64| -> (f64, ObjVal) {
        let mut host = MockHost {
            f_props: HashMap::new(),
            o_props: HashMap::new(),
            written_ids: Vec::new(),
        };
        let mut f_regs = vec![0.0; prog.f_reg_count as usize];
        let mut o_regs = vec![ObjVal::Empty; prog.o_reg_count as usize];
        f_regs[idx_reg] = raw_idx;
        prog.exec_full(&mut f_regs, &mut o_regs, &mut host);
        let num = host.f_props[&("dot".into(), "opacity".into())][0];
        let text = host
            .o_props
            .get(&("label".into(), "text".into()))
            .cloned()
            .unwrap_or(ObjVal::Empty);
        (num, text)
    };

    assert_eq!(eval_at(0.0), (10.0, ObjVal::Str(Arc::from("a"))));
    assert_eq!(eval_at(-0.0), (10.0, ObjVal::Str(Arc::from("a"))));
    assert_eq!(eval_at(1.0), (20.0, ObjVal::Str(Arc::from("b"))));

    for bad in [1.9, 0.5, -1.0, f64::NAN, f64::INFINITY, 99.0] {
        let (num, text) = eval_at(bad);
        assert!(num.is_nan(), "expected NaN for scalar list index {bad}, got {num}");
        assert_eq!(text, ObjVal::Empty, "expected Empty for str list index {bad}");
    }
}

#[test]
fn mix_parity_and_interp_nan_safety_in_shared_evaluator() {
    use crate::timeline::Value;
    use crate::timeline::eval_shared::eval_builtin_fn;

    let mix_num = eval_builtin_fn("mix", &[Value::Num(10.0), Value::Num(30.0), Value::Num(0.25)])
        .expect("mix scalar");
    assert_eq!(mix_num, Value::Num(15.0));

    let mix_vec2 = eval_builtin_fn(
        "mix",
        &[
            Value::Vec2([0.0, 10.0]),
            Value::Vec2([20.0, 30.0]),
            Value::Num(0.5),
        ],
    )
    .expect("mix vec2");
    assert_eq!(mix_vec2, Value::Vec2([10.0, 20.0]));

    let nan_xs = eval_builtin_fn(
        "interp",
        &[
            Value::Num(0.5),
            Value::List(vec![Value::Num(0.0), Value::Num(f64::NAN), Value::Num(1.0)].into()),
            Value::List(vec![Value::Num(10.0), Value::Num(20.0), Value::Num(30.0)].into()),
        ],
    )
    .expect("interp with NaN xs should not panic");
    match nan_xs {
        Value::Num(v) => assert!(v.is_nan()),
        other => panic!("expected Value::Num(NaN), got {other:?}"),
    }
}
