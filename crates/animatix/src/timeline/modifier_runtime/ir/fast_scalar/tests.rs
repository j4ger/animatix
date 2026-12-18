use std::collections::HashMap;
use std::sync::Arc;

use smallvec::SmallVec;

use super::super::lower::compile_expr;
use super::plan::FastPlanStep;
use super::{compile_fast_scalar_plan_1, compile_fast_scalar_plan_2, compile_fast_vec2_plan_1};
use crate::ast::Stmt;
use crate::test_support::parse;
use crate::timeline::Value;
use crate::timeline::builtins::standard_environment;
use crate::timeline::env::CapturedEnv;
use crate::timeline::evolve::{BakedData, BakedSeries, BakedTrackState};

fn parse_compiled_expr(src: &str) -> super::super::CompiledExpr {
    let wrapped = format!("let __x = {src}\n");
    let stmts = parse(&wrapped);
    let Some(Stmt::LetDecl { value, .. }) = stmts.into_iter().next() else {
        panic!("expected LetDecl");
    };
    compile_expr(&value).expect("compiles to CompiledExpr")
}

fn parse_fn_value(src: &str) -> (String, Value) {
    let stmts = parse(src);
    let (name, params, return_type, body) = crate::timeline::fn_eval::collect_user_fns(&stmts)
        .into_iter()
        .next()
        .expect("expected user fn");
    let val = Value::UserFn {
        name: name.clone(),
        params: Arc::new(params),
        return_type,
        body: Arc::new(body),
        function_context: None,
        definition_path: None,
        component_scope: None,
    };
    (name, val)
}

#[test]
fn scalar_and_indexed_vec_baked_series_compile_and_reject_unindexed_non_scalar() {
    let mut env = standard_environment();
    let mut signals = HashMap::new();
    let th = BakedSeries {
        start_s: 0.0,
        end_s: 2.0,
        sample_rate_hz: 2.0,
        data: BakedData::Number(Arc::from([0.0_f64, 1.0, 2.0, 3.0, 4.0])),
    };
    let pos2 = BakedSeries {
        start_s: 0.0,
        end_s: 1.0,
        sample_rate_hz: 2.0,
        data: BakedData::Vec2(Arc::from([[1.0_f64, 10.0], [3.0, 30.0], [5.0, 50.0]])),
    };
    signals.insert("th".to_string(), BakedTrackState::Baked(th.clone()));
    signals.insert("pos2".to_string(), BakedTrackState::Baked(pos2.clone()));
    env.baked_signals = Some(Arc::new(signals));

    // Unindexed non-scalar BakedSeries in scalar context returns None at compile time.
    let unindexed = parse_compiled_expr("pos2(s) + 1.0");
    assert!(compile_fast_scalar_plan_1(&unindexed, "s", &env, None).is_none());

    // Component-indexed Vec2 BakedSeries + 1D scalar BakedSeries succeed.
    let indexed = parse_compiled_expr("pos2(s).x + pos2(s)[1] + th(s)");
    let plan = compile_fast_scalar_plan_1(&indexed, "s", &env, None)
        .expect("indexed Vec2 + scalar BakedSeries should compile");

    let mut scratch = SmallVec::new();
    for s in [-0.5_f64, 0.0, 0.25, 0.75, 1.0, 2.5] {
        let got = plan.eval_1(s, &mut scratch);
        let Value::Vec2([px, py]) = pos2.evaluate(s) else {
            panic!("expected Vec2");
        };
        let Value::Num(tv) = th.evaluate(s) else {
            panic!("expected Num");
        };
        assert!((got - (px + py + tv)).abs() < 1e-12, "mismatch at s={s}");
    }
}

#[test]
fn inlines_pure_user_fn_and_closure_evaluating_arguments_and_lets_once() {
    let mut env = standard_environment();
    let mut signals = HashMap::new();
    signals.insert(
        "theta".to_string(),
        BakedTrackState::Baked(BakedSeries {
            start_s: 0.0,
            end_s: 1.0,
            sample_rate_hz: 2.0,
            data: BakedData::Number(Arc::from([0.2_f64, 0.7, 1.2])),
        }),
    );
    env.baked_signals = Some(Arc::new(signals));
    env.set("L1", Value::Num(200.0));

    // Argument `a` appears 3 times inside `triple_use`, and `let t1 = theta(s)` appears twice.
    let (fn1_name, fn1_val) =
        parse_fn_value("fn triple_use(a, scale = 2.0) {\n    return (a + a * a) * scale\n}\n");
    let (bob_name, bob_val) = parse_fn_value(
        "fn bob(s) {\n    let t1 = theta(s)\n    return (L1 * sin(t1), -L1 * cos(t1) + triple_use(sin(t1)))\n}\n",
    );
    env.set(&fn1_name, fn1_val);
    env.set(&bob_name, bob_val);

    let closure_body = parse_compiled_expr("u * 3.0 + bias");
    let mut cap_map = HashMap::new();
    cap_map.insert("bias".to_string(), Value::Num(5.0));
    env.set(
        "shift",
        Value::Closure(
            vec!["u".to_string()],
            Box::new(closure_body),
            CapturedEnv(Arc::new(cap_map)),
        ),
    );

    let call_expr = parse_compiled_expr("(bob(s).x, shift(bob(s).y))");
    let vec_plan = compile_fast_vec2_plan_1(&call_expr, "s", &env, None)
        .expect("nested UserFn + Closure + BakedSeries Vec2 plan should compile");

    // Verify `theta(s)` is sampled only twice across the two `bob(s)` calls (not 4x for sin+cos),
    // and each `sin(t1)` argument passed to `triple_use` is materialized into a single `Let` step.
    let sample_steps = vec_plan
        .steps
        .iter()
        .filter(|step| matches!(step, FastPlanStep::SampleBakedSeries { .. }))
        .count();
    assert_eq!(sample_steps, 2, "let t1 = theta(s) should sample once per bob(s) call");

    let mut scratch = SmallVec::new();
    let [vx, vy] = vec_plan.eval_1(0.25, &mut scratch);
    let th = 0.45_f64;
    let st = th.sin();
    let expected_x = 200.0 * st;
    let expected_y = (-200.0 * th.cos() + (st + st * st) * 2.0) * 3.0 + 5.0;
    assert!((vx - expected_x).abs() < 1e-11);
    assert!((vy - expected_y).abs() < 1e-11);

    // 2-arg heatmap scalar plan calling UserFn with named argument also compiles cleanly.
    let heat_expr = parse_compiled_expr("triple_use(scale: 0.5, a: x - y)");
    let heat_plan = compile_fast_scalar_plan_2(&heat_expr, "x", "y", &env, None)
        .expect("2-arg plan with named UserFn call should compile");
    let d = 1.5_f64;
    assert!((heat_plan.eval_2(2.0, 0.5, &mut scratch) - (d + d * d) * 0.5).abs() < 1e-12);
}

#[test]
fn recursion_depth_limit_guards_cyclic_or_too_deep_inlining() {
    let mut env = standard_environment();
    // Self-recursive UserFn must cleanly return None once depth > 8 instead of overflowing.
    let (rec_name, rec_val) = parse_fn_value(
        "fn rec(x) {\n    if x <= 0.0 {\n        return 0.0\n    } else {\n        return rec(x - 1.0) + 1.0\n    }\n}\n",
    );
    env.set(&rec_name, rec_val);
    let rec_call = parse_compiled_expr("rec(s)");
    assert!(compile_fast_scalar_plan_1(&rec_call, "s", &env, None).is_none());

    // Chain of 8 helper functions (f8 -> f7 -> ... -> f1) succeeds (depth == 8),
    // while adding f9 (depth == 9 > 8) returns None.
    for i in 1..=9 {
        let src = if i == 1 {
            "fn f1(x) {\n    return x + 1.0\n}\n".to_string()
        } else {
            format!("fn f{i}(x) {{\n    return f{}(x) + 1.0\n}}\n", i - 1)
        };
        let (name, val) = parse_fn_value(&src);
        env.set(&name, val);
    }
    let ok_8 = parse_compiled_expr("f8(s)");
    let mut scratch = SmallVec::new();
    let plan_8 = compile_fast_scalar_plan_1(&ok_8, "s", &env, None)
        .expect("chain of depth 8 must inline cleanly");
    assert!((plan_8.eval_1(10.0, &mut scratch) - 18.0).abs() < 1e-12);

    let too_deep_9 = parse_compiled_expr("f9(s)");
    assert!(
        compile_fast_scalar_plan_1(&too_deep_9, "s", &env, None).is_none(),
        "chain of depth 9 (> MAX_INLINE_DEPTH) must return None"
    );
}

#[test]
fn unrolls_fourier_series_for_loops_and_matches_interpreter() {
    let mut env = standard_environment();

    // General interpreter evaluates `let sum = sum + ...` via function-local rebinding.
    let (let_name, let_fn) = parse_fn_value(
        "fn fourier_let(x) -> Num {\n    let sum = 0.0\n    for k in range(1, 13) {\n        let sum = sum + sin(k * x) / k\n    }\n    return sum\n}\n",
    );
    // Compound assignment `sum += ...` unrolls identically.
    let (assign_name, assign_fn) = parse_fn_value(
        "fn fourier_assign(x) -> Num {\n    let sum = 0.0\n    for k in range(1, 13) {\n        sum += sin(k * x) / k\n    }\n    return sum\n}\n",
    );
    // Outer `k` must remain intact after `for k in ...` (hygienic renaming), plus std::range + list + tuple + index_var.
    let (hygiene_name, hygiene_fn) = parse_fn_value(
        "fn hygiene_and_iterables(x) -> Num {\n    let k = 100.0\n    let acc = 1.0\n    for k in std::range(start: 1, end: 7, step: 2) {\n        let acc = acc + sin(k * x)\n    }\n    for w, idx in {0.5, 1.5, 2.5} {\n        let acc = acc + w * (idx + 1.0)\n    }\n    for c in (2.0, 3.0) {\n        let acc = acc - c\n    }\n    return acc + k\n}\n",
    );
    env.set(&let_name, let_fn);
    env.set(&assign_name, assign_fn);
    env.set(&hygiene_name, hygiene_fn);

    let let_call = parse_compiled_expr("fourier_let(x)");
    let assign_call = parse_compiled_expr("fourier_assign(x)");
    let hygiene_call = parse_compiled_expr("hygiene_and_iterables(x)");

    let let_plan = compile_fast_scalar_plan_1(&let_call, "x", &env, None)
        .expect("fourier_let UserFn should compile to FastScalarPlan");
    let assign_plan = compile_fast_scalar_plan_1(&assign_call, "x", &env, None)
        .expect("fourier_assign UserFn should compile to FastScalarPlan");
    let hygiene_plan = compile_fast_scalar_plan_1(&hygiene_call, "x", &env, None)
        .expect("hygiene_and_iterables UserFn should compile to FastScalarPlan");

    let xs = [-2.5_f64, -0.3, 0.75, 2.1];
    let mut scratch = SmallVec::new();
    let mut scratch4 = SmallVec::new();

    let batch_let = let_plan.eval_1_batch4(xs, &mut scratch4);
    let batch_assign = assign_plan.eval_1_batch4(xs, &mut scratch4);

    for (lane, &x) in xs.iter().enumerate() {
        let mut interp_env = env.clone();
        interp_env.set("x", Value::Num(x));
        let ast_let = crate::ast::Expr::call("fourier_let", vec![crate::ast::Expr::Num(x)]);
        let Value::Num(expected) = crate::timeline::utils::evaluate_expr(&ast_let, &interp_env)
            .expect("interpreter evaluates fourier_let")
        else {
            panic!("expected Num from interpreter");
        };

        let got_let = let_plan.eval_1(x, &mut scratch);
        let got_assign = assign_plan.eval_1(x, &mut scratch);
        assert!(
            (got_let - expected).abs() < 1e-12,
            "fourier_let mismatch at x={x}: got={got_let}, expected={expected}"
        );
        assert!(
            (got_assign - expected).abs() < 1e-12,
            "fourier_assign mismatch at x={x}: got={got_assign}, expected={expected}"
        );
        assert_eq!(batch_let[lane].to_bits(), got_let.to_bits());
        assert_eq!(batch_assign[lane].to_bits(), got_assign.to_bits());

        let ast_hygiene =
            crate::ast::Expr::call("hygiene_and_iterables", vec![crate::ast::Expr::Num(x)]);
        let Value::Num(expected_hygiene) =
            crate::timeline::utils::evaluate_expr(&ast_hygiene, &interp_env)
                .expect("interpreter evaluates hygiene_and_iterables")
        else {
            panic!("expected Num from interpreter");
        };
        let got_hygiene = hygiene_plan.eval_1(x, &mut scratch);
        assert!(
            (got_hygiene - expected_hygiene).abs() < 1e-12,
            "hygiene mismatch at x={x}: got={got_hygiene}, expected={expected_hygiene}"
        );
    }

    // Verify SubAssign and MulAssign in compound assignment loops.
    let (ops_name, ops_fn) = parse_fn_value(
        "fn compound_ops(x) -> Num {\n    let acc = x\n    for k in range(1, 4) {\n        acc *= 2.0\n        acc -= k\n    }\n    return acc\n}\n",
    );
    env.set(&ops_name, ops_fn);
    let ops_call = parse_compiled_expr("compound_ops(x)");
    let ops_plan = compile_fast_scalar_plan_1(&ops_call, "x", &env, None)
        .expect("compound_ops should compile");
    // ((x*2 - 1)*2 - 2)*2 - 3 = 8*x - 11
    assert!((ops_plan.eval_1(3.0, &mut scratch) - 13.0).abs() < 1e-12);
}

#[test]
fn for_loop_unroll_rejects_oversized_and_dynamic_bounds() {
    let mut env = standard_environment();

    // Exactly MAX_UNROLL_ITERS (64) compiles cleanly.
    let (ok64_name, ok64_fn) = parse_fn_value(
        "fn loop64(x) -> Num {\n    let s = 0.0\n    for k in range(0, 64) {\n        s += x\n    }\n    return s\n}\n",
    );
    env.set(&ok64_name, ok64_fn);
    let ok64_call = parse_compiled_expr("loop64(x)");
    let ok64_plan = compile_fast_scalar_plan_1(&ok64_call, "x", &env, None)
        .expect("64-iteration loop must compile");
    let mut scratch = SmallVec::new();
    assert!((ok64_plan.eval_1(1.5, &mut scratch) - 96.0).abs() < 1e-12);

    // 65 iterations (> MAX_UNROLL_ITERS) returns None.
    let (over_name, over_fn) = parse_fn_value(
        "fn loop65(x) -> Num {\n    let s = 0.0\n    for k in range(0, 65) {\n        s += x\n    }\n    return s\n}\n",
    );
    env.set(&over_name, over_fn);
    let over_call = parse_compiled_expr("loop65(x)");
    assert!(
        compile_fast_scalar_plan_1(&over_call, "x", &env, None).is_none(),
        "loop exceeding MAX_UNROLL_ITERS must return None"
    );

    // Dynamic range bound returns None.
    let (dyn_name, dyn_fn) = parse_fn_value(
        "fn dyn_loop(x, n) -> Num {\n    let s = 0.0\n    for k in range(0, n) {\n        s += x * k\n    }\n    return s\n}\n",
    );
    env.set(&dyn_name, dyn_fn);
    let dyn_call = parse_compiled_expr("dyn_loop(x, y)");
    assert!(
        compile_fast_scalar_plan_2(&dyn_call, "x", "y", &env, None).is_none(),
        "dynamic-bound loop must return None"
    );

    // Non-constant list iterable returns None.
    let (dyn_list_name, dyn_list_fn) = parse_fn_value(
        "fn dyn_list(x) -> Num {\n    let s = 0.0\n    for v in {x, x + 1.0} {\n        s += v\n    }\n    return s\n}\n",
    );
    env.set(&dyn_list_name, dyn_list_fn);
    let dyn_list_call = parse_compiled_expr("dyn_list(x)");
    assert!(
        compile_fast_scalar_plan_1(&dyn_list_call, "x", &env, None).is_none(),
        "non-constant list iterable must return None"
    );
}

#[test]
fn flat_bytecode_scalar_and_batch4_match_tree_eval_across_all_ops() {
    let mut env = standard_environment();
    let mut signals = HashMap::new();
    let wave = BakedSeries {
        start_s: 0.0,
        end_s: 2.0,
        sample_rate_hz: 4.0,
        data: BakedData::Number(Arc::from([0.0_f64, 0.4, 0.9, 1.2, 1.0, 0.6, 0.2, -0.1, -0.5])),
    };
    signals.insert("wave".to_string(), BakedTrackState::Baked(wave));
    env.baked_signals = Some(Arc::new(signals));

    // 1-arg plan covering arithmetic, transcendentals, Select, panic-safe Clamp (with inverted bounds
    // in the inactive Select branch!), and deduplicated BakedSeries sampling.
    let expr1 = parse_compiled_expr(
        "sin(x * 1.5) + cos(x) * 0.5 + sqrt(abs(x) + 0.25) + pow(abs(x) + 1.0, 1.25) \
         + atan2(x, 2.0) + wave(abs(x)) + wave(abs(x) * 0.5) \
         + (if x >= 0.0 { clamp(x, 0.0, 1.0) } else { clamp(x, -1.0, 0.0) }) \
         + (if x > 0.0 { clamp(x, 0.0, x) } else { clamp(x, x, 0.0) })",
    );
    let plan1 =
        compile_fast_scalar_plan_1(&expr1, "x", &env, None).expect("1-arg plan should compile");

    // Verify series table deduplicated the two `wave(...)` samples into 1 BakedSeries entry.
    assert_eq!(plan1.bytecode.series.len(), 1, "identical BakedSeries should be deduplicated");

    let xs1 = [-1.75_f64, -0.25, 0.5, 1.6];
    let mut scratch1 = SmallVec::new();
    let mut tree_scratch = SmallVec::new();
    let mut batch_scratch = SmallVec::new();
    let batch1 = plan1.eval_1_batch4(xs1, &mut batch_scratch);
    for (lane, &x) in xs1.iter().enumerate() {
        let tree = plan1.eval_1_tree(x, &mut tree_scratch);
        let bc = plan1.eval_1(x, &mut scratch1);
        assert_eq!(bc.to_bits(), tree.to_bits(), "eval_1 mismatch at x={x}: bc={bc}, tree={tree}");
        assert_eq!(
            batch1[lane].to_bits(),
            tree.to_bits(),
            "eval_1_batch4 mismatch at lane={lane} x={x}: batch={}, tree={tree}",
            batch1[lane]
        );
    }

    // 2-arg plan covering atan2(y, x), hypot, lerp, step, min, max, mod, and eager-Select Clamp safety.
    let expr2 = parse_compiled_expr(
        "atan2(y, x) + sin(x * y) - cos(x - y) + sqrt(x * x + y * y + 0.1) \
         + pow(abs(x) + 1.0, 0.5) + (if x <= y { clamp(x + y, x, y) } else { clamp(x + y, y, x) }) \
         + wave(abs(x) * 0.5)",
    );
    let plan2 = compile_fast_scalar_plan_2(&expr2, "x", "y", &env, None)
        .expect("2-arg plan should compile");

    let xs2 = [-1.2_f64, 0.8, 2.0, -0.5];
    let ys2 = [0.7_f64, -1.3, 2.0, 1.4];
    let batch2 = plan2.eval_2_batch4(xs2, ys2, &mut batch_scratch);
    for lane in 0..4 {
        let (x, y) = (xs2[lane], ys2[lane]);
        let tree = plan2.eval_2_tree(x, y, &mut tree_scratch);
        let bc = plan2.eval_2(x, y, &mut scratch1);
        assert_eq!(
            bc.to_bits(),
            tree.to_bits(),
            "eval_2 mismatch at ({x}, {y}): bc={bc}, tree={tree}"
        );
        assert_eq!(
            batch2[lane].to_bits(),
            tree.to_bits(),
            "eval_2_batch4 mismatch at lane={lane} ({x}, {y}): batch={}, tree={tree}",
            batch2[lane]
        );
    }
}
