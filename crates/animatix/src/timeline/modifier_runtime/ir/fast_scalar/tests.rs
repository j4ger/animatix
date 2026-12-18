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
