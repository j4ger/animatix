use super::*;
use crate::timeline::compiler::{CompileContext, HirTy, compile_expr};
use animatix_core::builtins::scalar::{BuiltinCaps, builtin_caps};
use smallvec::SmallVec;

#[test]
fn every_scalar_op_and_alias_is_registered_in_standard_env() {
    let env = standard_environment();
    for &op in ScalarOp::ALL {
        assert!(
            matches!(env.get(op.canonical_name()), Some(Value::NativeFn(_))),
            "ScalarOp `{}` missing from standard_environment()",
            op.canonical_name()
        );
        for &alias in op.aliases() {
            assert!(
                matches!(env.get(alias), Some(Value::NativeFn(_))),
                "ScalarOp alias `{alias}` missing from standard_environment()"
            );
        }
    }
}

#[test]
fn every_math_const_and_named_color_is_registered_and_vm_lowerable() {
    let env = standard_environment();
    let ctx = CompileContext::default();
    let mut scratch = SmallVec::new();
    for &c in MathConst::ALL {
        for &name in c.names() {
            let Some(Value::Num(v)) = env.get(name) else {
                panic!("MathConst `{name}` missing from standard_environment()");
            };
            assert_eq!(v.to_bits(), c.value().to_bits());
            let expr = animatix_syntax::ast::Expr::Ident(name.to_string());
            let prog = compile_expr(&expr, &ctx)
                .unwrap_or_else(|e| panic!("MathConst `{name}` failed to compile in VM: {e:?}"));
            let out = prog.eval_scalar_1(0.0, &mut scratch);
            assert_eq!(out.to_bits(), c.value().to_bits(), "VM mismatch for `{name}`");
        }
    }
    for &c in NamedColor::ALL {
        for name in [c.canonical_name(), c.uppercase_name()] {
            let Some(Value::Color(rgba)) = env.get(name) else {
                panic!("NamedColor `{name}` missing from standard_environment()");
            };
            assert_eq!(rgba, c.rgba());
        }
    }
}

#[test]
fn vm_call_scalar_ops_match_core_eval() {
    let samples = [0.25_f64, 0.5, 0.75];
    let mut scratch = SmallVec::new();
    for &op in ScalarOp::ALL {
        if !op.caps().contains(BuiltinCaps::VM_CAPABLE) {
            continue;
        }
        let (ctx, args) = match op.arity() {
            ScalarArity::Unary => (
                CompileContext::default().with_param("x", HirTy::Scalar),
                vec![animatix_syntax::ast::Expr::Ident("x".to_string())],
            ),
            ScalarArity::Binary => (
                CompileContext::default()
                    .with_param("x", HirTy::Scalar)
                    .with_param("y", HirTy::Scalar),
                vec![
                    animatix_syntax::ast::Expr::Ident("x".to_string()),
                    animatix_syntax::ast::Expr::Ident("y".to_string()),
                ],
            ),
            ScalarArity::Ternary => (
                CompileContext::default()
                    .with_param("x", HirTy::Scalar)
                    .with_param("y", HirTy::Scalar),
                vec![
                    animatix_syntax::ast::Expr::Ident("x".to_string()),
                    animatix_syntax::ast::Expr::Ident("y".to_string()),
                    animatix_syntax::ast::Expr::Num(samples[2]),
                ],
            ),
        };
        let expr = animatix_syntax::ast::Expr::call(op.canonical_name(), args);
        let prog = compile_expr(&expr, &ctx).unwrap_or_else(|e| {
            panic!("VM_CAPABLE ScalarOp `{}` failed to compile: {e:?}", op.canonical_name())
        });
        let vm_val = match op.arity() {
            ScalarArity::Unary => prog.eval_scalar_1(samples[0], &mut scratch),
            ScalarArity::Binary | ScalarArity::Ternary => {
                prog.eval_scalar_2(samples[0], samples[1], &mut scratch)
            },
        };
        let core_val = match op.arity() {
            ScalarArity::Unary => op.eval1(samples[0]),
            ScalarArity::Binary => op.eval2(samples[0], samples[1]),
            ScalarArity::Ternary => op.eval3(samples[0], samples[1], samples[2]),
        };
        if core_val.is_nan() {
            assert!(vm_val.is_nan(), "expected NaN for `{}`", op.canonical_name());
        } else {
            assert!(
                (vm_val - core_val).abs() < 1e-12,
                "VM vs core mismatch for `{}`: vm={vm_val}, core={core_val}",
                op.canonical_name()
            );
        }
    }
}

#[test]
fn inverted_clamp_is_panic_safe_in_tree_walker() {
    let out = crate::timeline::eval_shared::eval_builtin_fn(
        "clamp",
        &[Value::Num(5.0), Value::Num(10.0), Value::Num(0.0)],
    )
    .unwrap();
    assert!(out.as_num().is_nan());
}

#[test]
fn newly_exposed_hyperbolic_and_log_builtins_work_end_to_end() {
    let env = standard_environment();
    for name in ["sinh", "cosh", "tanh", "cbrt", "log2", "sign"] {
        assert!(env.get(name).is_some(), "`{name}` missing from env");
        assert!(builtin_caps(name).contains(BuiltinCaps::VM_CAPABLE));
        assert!(crate::timeline::eval_shared::eval_builtin_fn(name, &[Value::Num(8.0)]).is_ok());
    }
}

#[test]
fn tier2_stats_interp_and_vector_geometry_builtins_work() {
    use crate::timeline::eval_shared::eval_builtin_fn;
    let nums = Value::List(Arc::from([
        Value::Num(2.0),
        Value::Num(4.0),
        Value::Num(4.0),
        Value::Num(4.0),
        Value::Num(5.0),
        Value::Num(5.0),
        Value::Num(7.0),
        Value::Num(9.0),
    ]));
    assert!(
        (eval_builtin_fn("mean", std::slice::from_ref(&nums)).unwrap().as_num() - 5.0).abs()
            < 1e-12
    );
    assert!(
        (eval_builtin_fn("variance", std::slice::from_ref(&nums)).unwrap().as_num() - 4.0).abs()
            < 1e-12
    );
    assert!(
        (eval_builtin_fn("std_dev", std::slice::from_ref(&nums)).unwrap().as_num() - 2.0).abs()
            < 1e-12
    );
    assert!(
        (eval_builtin_fn("list_min", std::slice::from_ref(&nums)).unwrap().as_num() - 2.0).abs()
            < 1e-12
    );
    assert!(
        (eval_builtin_fn("list_max", std::slice::from_ref(&nums)).unwrap().as_num() - 9.0).abs()
            < 1e-12
    );
    assert!(
        (eval_builtin_fn(
            "prod",
            &[Value::List(Arc::from([
                Value::Num(2.0),
                Value::Num(3.0),
                Value::Num(4.0)
            ]))]
        )
        .unwrap()
        .as_num()
            - 24.0)
            .abs()
            < 1e-12
    );
    assert_eq!(eval_builtin_fn("prod", &[Value::List(Arc::from([]))]).unwrap().as_num(), 1.0);
    let cs = eval_builtin_fn(
        "cumsum",
        &[Value::List(Arc::from([
            Value::Num(1.0),
            Value::Num(2.0),
            Value::Num(3.0),
        ]))],
    )
    .unwrap();
    let Value::List(cs_items) = cs else {
        panic!("expected list")
    };
    assert_eq!(cs_items.iter().map(Value::as_num).collect::<Vec<_>>(), vec![1.0, 3.0, 6.0]);

    let xs = Value::List(Arc::from([Value::Num(0.0), Value::Num(2.0), Value::Num(4.0)]));
    let ys = Value::List(Arc::from([Value::Num(0.0), Value::Num(10.0), Value::Num(20.0)]));
    assert!(
        (eval_builtin_fn("interp", &[Value::Num(1.0), xs.clone(), ys.clone()])
            .unwrap()
            .as_num()
            - 5.0)
            .abs()
            < 1e-12
    );
    assert!(
        (eval_builtin_fn("interp", &[Value::Num(-5.0), xs.clone(), ys.clone()])
            .unwrap()
            .as_num()
            - 0.0)
            .abs()
            < 1e-12
    );
    assert!(
        (eval_builtin_fn("interp", &[Value::Num(9.0), xs, ys]).unwrap().as_num() - 20.0).abs()
            < 1e-12
    );

    let rot = eval_builtin_fn(
        "rotate_vec2",
        &[
            Value::Vec2([1.0, 0.0]),
            Value::Num(std::f64::consts::FRAC_PI_2),
        ],
    )
    .unwrap();
    let Value::Vec2([rx, ry]) = rot else {
        panic!("expected Vec2")
    };
    assert!(rx.abs() < 1e-12 && (ry - 1.0).abs() < 1e-12);

    let refl =
        eval_builtin_fn("reflect", &[Value::Vec2([1.0, -1.0]), Value::Vec2([0.0, 1.0])]).unwrap();
    let Value::Vec2([fx, fy]) = refl else {
        panic!("expected Vec2")
    };
    assert!((fx - 1.0).abs() < 1e-12 && (fy - 1.0).abs() < 1e-12);

    let proj =
        eval_builtin_fn("project", &[Value::Vec2([3.0, 4.0]), Value::Vec2([1.0, 0.0])]).unwrap();
    let Value::Vec2([px, py]) = proj else {
        panic!("expected Vec2")
    };
    assert!((px - 3.0).abs() < 1e-12 && py.abs() < 1e-12);

    let ang = eval_builtin_fn("angle_between", &[Value::Vec2([1.0, 0.0]), Value::Vec2([0.0, 1.0])])
        .unwrap()
        .as_num();
    assert!((ang - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
}

#[test]
fn tier2_logspace_filter_and_reduce_work_in_env() {
    let env = standard_environment();
    let Value::NativeFn(logspace_fn) = env.get("logspace").unwrap() else {
        panic!()
    };
    let res = logspace_fn(
        &[
            Value::Num(0.0),
            Value::Num(2.0),
            Value::Num(3.0),
            Value::Num(10.0),
            Value::Bool(true),
        ],
        &env,
    )
    .unwrap();
    let Value::List(items) = res else { panic!() };
    let vals: Vec<f64> = items.iter().map(Value::as_num).collect();
    assert!((vals[0] - 1.0).abs() < 1e-12);
    assert!((vals[1] - 10.0).abs() < 1e-12);
    assert!((vals[2] - 100.0).abs() < 1e-12);

    let Value::NativeFn(filter_fn) = env.get("list_filter").unwrap() else {
        panic!()
    };
    let pred = Value::NativeFn(Arc::new(|args, _| Ok(Value::Bool(args[0].as_num() > 2.0))));
    let kept = filter_fn(
        &[
            Value::List(Arc::from([
                Value::Num(1.0),
                Value::Num(3.0),
                Value::Num(2.0),
                Value::Num(5.0),
            ])),
            pred,
        ],
        &env,
    )
    .unwrap();
    let Value::List(kept_items) = kept else {
        panic!()
    };
    assert_eq!(kept_items.iter().map(Value::as_num).collect::<Vec<_>>(), vec![3.0, 5.0]);

    let Value::NativeFn(reduce_fn) = env.get("list_reduce").unwrap() else {
        panic!()
    };
    let add =
        Value::NativeFn(Arc::new(|args, _| Ok(Value::Num(args[0].as_num() + args[1].as_num()))));
    let total = reduce_fn(
        &[
            Value::Num(10.0),
            Value::List(Arc::from([Value::Num(1.0), Value::Num(2.0), Value::Num(3.0)])),
            add,
        ],
        &env,
    )
    .unwrap();
    assert_eq!(total.as_num(), 16.0);
}

#[test]
fn domain_namespace_builtins_and_remap_work_end_to_end() {
    use crate::timeline::eval_shared::eval_builtin_fn;
    let env = standard_environment();

    // Bare prelude must not be polluted by new domain-only functions.
    for bare in [
        "damp",
        "refract",
        "angle_diff",
        "diff",
        "trapz",
        "bezier3",
        "gaussian",
    ] {
        assert!(env.get(bare).is_none(), "bare `{bare}` should not exist in prelude");
    }

    // Prelude remap / remap_clamped
    assert!(
        (eval_builtin_fn(
            "remap",
            &[
                Value::Num(5.0),
                Value::Num(0.0),
                Value::Num(10.0),
                Value::Num(100.0),
                Value::Num(200.0)
            ]
        )
        .unwrap()
        .as_num()
            - 150.0)
            .abs()
            < 1e-12
    );
    assert!(
        (eval_builtin_fn(
            "remap_clamped",
            &[
                Value::Num(15.0),
                Value::Num(0.0),
                Value::Num(10.0),
                Value::Num(100.0),
                Value::Num(200.0)
            ]
        )
        .unwrap()
        .as_num()
            - 200.0)
            .abs()
            < 1e-12
    );

    // phys::
    let damped = eval_builtin_fn(
        "phys::damp",
        &[
            Value::Num(0.0),
            Value::Num(10.0),
            Value::Num(2.0),
            Value::Num(0.5),
        ],
    )
    .unwrap()
    .as_num();
    assert!((damped - 10.0 * (1.0 - (-1.0_f64).exp())).abs() < 1e-12);
    let damped_v2 = eval_builtin_fn(
        "phys::damp",
        &[
            Value::Vec2([0.0, 0.0]),
            Value::Vec2([10.0, 20.0]),
            Value::Num(2.0),
            Value::Num(0.5),
        ],
    )
    .unwrap();
    let Value::Vec2([dx, dy]) = damped_v2 else {
        panic!("expected Vec2")
    };
    assert!((dx - damped).abs() < 1e-12 && (dy - 2.0 * damped).abs() < 1e-12);

    let clamped =
        eval_builtin_fn("phys::clamp_length", &[Value::Vec2([3.0, 4.0]), Value::Num(2.5)]).unwrap();
    let Value::Vec2([cx, cy]) = clamped else {
        panic!("expected Vec2")
    };
    assert!((cx - 1.5).abs() < 1e-12 && (cy - 2.0).abs() < 1e-12);

    let refr = eval_builtin_fn(
        "phys::refract",
        &[
            Value::Vec2([0.0, -1.0]),
            Value::Vec2([0.0, 1.0]),
            Value::Num(0.75),
        ],
    )
    .unwrap();
    let Value::Vec2([rx, ry]) = refr else {
        panic!("expected Vec2")
    };
    assert!(rx.abs() < 1e-12 && (ry + 1.0).abs() < 1e-12);

    let rot3 = eval_builtin_fn(
        "phys::rotate_vec3",
        &[
            Value::Vec3([1.0, 0.0, 0.0]),
            Value::Vec3([0.0, 0.0, 1.0]),
            Value::Num(std::f64::consts::FRAC_PI_2),
        ],
    )
    .unwrap();
    let Value::Vec3([r3x, r3y, r3z]) = rot3 else {
        panic!("expected Vec3")
    };
    assert!(r3x.abs() < 1e-12 && (r3y - 1.0).abs() < 1e-12 && r3z.abs() < 1e-12);

    let polar = eval_builtin_fn(
        "phys::from_polar",
        &[Value::Num(2.0), Value::Num(std::f64::consts::FRAC_PI_2)],
    )
    .unwrap();
    let Value::Vec2([px, py]) = polar else {
        panic!("expected Vec2")
    };
    assert!(px.abs() < 1e-12 && (py - 2.0).abs() < 1e-12);

    let sph = eval_builtin_fn(
        "phys::from_spherical",
        &[Value::Num(3.0), Value::Num(0.0), Value::Num(0.0)],
    )
    .unwrap();
    let Value::Vec3([sx, sy, sz]) = sph else {
        panic!("expected Vec3")
    };
    assert!(sx.abs() < 1e-12 && (sy - 3.0).abs() < 1e-12 && sz.abs() < 1e-12);

    // stats::
    let vals = Value::List(Arc::from([
        Value::Num(3.0),
        Value::Num(1.0),
        Value::Num(4.0),
        Value::Num(2.0),
    ]));
    assert_eq!(
        eval_builtin_fn("stats::arg_min", std::slice::from_ref(&vals)).unwrap().as_num(),
        1.0
    );
    assert_eq!(
        eval_builtin_fn("stats::arg_max", std::slice::from_ref(&vals)).unwrap().as_num(),
        2.0
    );
    let diffs = eval_builtin_fn("stats::diff", &[vals]).unwrap();
    let Value::List(d_items) = diffs else {
        panic!("expected List")
    };
    assert_eq!(d_items.len(), 3);
    assert!((d_items[0].as_num() + 2.0).abs() < 1e-12 && (d_items[1].as_num() - 3.0).abs() < 1e-12);

    let xs = Value::List(Arc::from([Value::Num(0.0), Value::Num(1.0), Value::Num(2.0)]));
    let ys = Value::List(Arc::from([Value::Num(0.0), Value::Num(2.0), Value::Num(4.0)]));
    assert!((eval_builtin_fn("stats::trapz", &[xs, ys]).unwrap().as_num() - 4.0).abs() < 1e-12);

    // curve::
    let b2 = eval_builtin_fn(
        "curve::bezier2",
        &[
            Value::Num(0.0),
            Value::Num(2.0),
            Value::Num(4.0),
            Value::Num(0.5),
        ],
    )
    .unwrap()
    .as_num();
    assert!((b2 - 2.0).abs() < 1e-12);
    let b3 = eval_builtin_fn(
        "curve::bezier3",
        &[
            Value::Vec2([0.0, 0.0]),
            Value::Vec2([0.0, 2.0]),
            Value::Vec2([2.0, 2.0]),
            Value::Vec2([2.0, 0.0]),
            Value::Num(0.5),
        ],
    )
    .unwrap();
    let Value::Vec2([bx, by]) = b3 else {
        panic!("expected Vec2")
    };
    assert!((bx - 1.0).abs() < 1e-12 && (by - 1.5).abs() < 1e-12);
    let cr = eval_builtin_fn(
        "curve::catmull_rom",
        &[
            Value::Num(0.0),
            Value::Num(1.0),
            Value::Num(2.0),
            Value::Num(3.0),
            Value::Num(0.5),
        ],
    )
    .unwrap()
    .as_num();
    assert!((cr - 1.5).abs() < 1e-12);
    let pulse_mid = eval_builtin_fn(
        "curve::smooth_pulse",
        &[
            Value::Num(0.0),
            Value::Num(2.0),
            Value::Num(0.4),
            Value::Num(1.0),
        ],
    )
    .unwrap()
    .as_num();
    let pulse_out = eval_builtin_fn(
        "curve::smooth_pulse",
        &[
            Value::Num(0.0),
            Value::Num(2.0),
            Value::Num(0.4),
            Value::Num(2.5),
        ],
    )
    .unwrap()
    .as_num();
    assert!((pulse_mid - 1.0).abs() < 1e-12 && pulse_out.abs() < 1e-12);

    // QualifiedPath VM lowering & execution for namespaced ScalarOp
    let ctx = CompileContext::default().with_param("x", HirTy::Scalar);
    let q_expr = animatix_syntax::ast::Expr::Call(
        Box::new(animatix_syntax::ast::Expr::QualifiedPath(vec![
            "curve".into(),
            "gaussian".into(),
        ])),
        vec![
            animatix_syntax::ast::CallArgument::positional(animatix_syntax::ast::Expr::Ident(
                "x".into(),
            )),
            animatix_syntax::ast::CallArgument::positional(animatix_syntax::ast::Expr::Num(0.0)),
            animatix_syntax::ast::CallArgument::positional(animatix_syntax::ast::Expr::Num(1.0)),
        ],
    );
    let prog = compile_expr(&q_expr, &ctx).expect("curve::gaussian should compile in VM");
    let mut scratch = SmallVec::new();
    assert!((prog.eval_scalar_1(0.0, &mut scratch) - 1.0).abs() < 1e-12);
}
