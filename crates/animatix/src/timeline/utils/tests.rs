use std::collections::HashMap;

use super::*;
use crate::ast::{BinaryOp, CallArgument, Expr, Time};
use crate::timeline::env::{CapturedEnv, Environment, EvalError, Value};
use crate::timeline::load_standard_library;
use crate::timeline::modifier_runtime::ir::{CompiledExpr, compile_expr};
use crate::timeline::property_track::TrackAccessor;

fn compiled_body(body: Expr) -> Box<CompiledExpr> {
    Box::new(compile_expr(&body).expect("test closure body should compile"))
}

#[test]
fn eval_cache_reflects_env_mutations() {
    // Same env instance, unmutated → cached value is reused.
    let mut env = Environment::new();
    env.set("x", Value::Num(2.0));
    let expr = Expr::call("sin", vec![Expr::Ident("x".to_string())]);
    let first = evaluate_expr(&expr, &env).expect("eval should succeed");

    // Mutating the environment must invalidate memoized values even
    // though the (expr, instance) pair is unchanged.
    env.set("x", Value::Num(0.0));
    let second = evaluate_expr(&expr, &env).expect("eval should succeed");
    assert_eq!(first.as_num(), 2.0f64.sin());
    assert_eq!(second.as_num(), 0.0f64.sin());

    // A clone shares contents but not cache identity: mutating one side
    // must never corrupt the other's memoized values.
    let mut clone = env.clone();
    clone.set("x", Value::Num(std::f64::consts::FRAC_PI_2));
    let from_clone = evaluate_expr(&expr, &clone).expect("eval should succeed");
    let from_original = evaluate_expr(&expr, &env).expect("eval should succeed");
    assert_eq!(from_clone.as_num(), 1.0);
    assert_eq!(from_original.as_num(), 0.0f64.sin());
}

#[test]
fn direct_overrides_removal_invalidates_cache() {
    // Code paths that mutate `overrides` directly (e.g. loop-variable
    // cleanup) must bump the stamp via mark_mutated.
    let mut env = Environment::new();
    env.set("loop_var", Value::Num(3.0));
    let expr = Expr::Binary(
        Box::new(Expr::Ident("loop_var".to_string())),
        BinaryOp::Add,
        Box::new(Expr::Num(1.0)),
    );
    let with_var = evaluate_expr(&expr, &env).expect("eval should succeed");
    assert_eq!(with_var.as_num(), 4.0);

    env.overrides.remove("loop_var");
    env.mark_mutated();
    let without_var = evaluate_expr(&expr, &env);
    assert!(without_var.is_err(), "removed variable must no longer resolve");
}

#[test]
fn test_evaluate_closure() {
    // Use an env with a (empty) base to satisfy the stdlib-base invariant
    // checked by the debug_assert in evaluate_call.
    let mut env = Environment::with_base(std::sync::Arc::new(Default::default()));
    let closure = Value::Closure(
        vec!["x".to_string()],
        compiled_body(Expr::Binary(
            Box::new(Expr::Ident("x".to_string())),
            BinaryOp::Mul,
            Box::new(Expr::Num(2.0)),
        )),
        CapturedEnv::default(),
    );
    env.set("f", closure);

    let call_expr = Expr::call("f", vec![Expr::Num(4.0)]);
    let result = evaluate_expr(&call_expr, &env).expect("Evaluation failed");

    assert_eq!(result, Value::Num(8.0));
}

#[test]
fn string_length_is_a_property() {
    let mut env = Environment::new();
    env.set("text", Value::Str("字!".to_string()));
    let expr = Expr::Field(Box::new(Expr::Ident("text".into())), "length".into());

    let result = evaluate_expr(&expr, &env).unwrap();
    let call = Expr::Call(Box::new(expr), vec![]);
    assert!(
        evaluate_expr(&call, &env)
            .unwrap_err()
            .to_string()
            .contains("without parentheses")
    );
    assert_eq!(result.as_num(), 4.0);
    let char_count = Expr::Field(Box::new(Expr::Ident("text".into())), "char_count".into());
    assert_eq!(evaluate_expr(&char_count, &env).unwrap().as_num(), 2.0);
}

#[test]
fn list_get_rejects_non_integer_and_negative_indices_like_bracket_indexing() {
    let mut env = Environment::new();
    env.set("items", Value::List(vec![Value::Num(10.0), Value::Num(20.0)].into()));
    for raw in [-1.0, 1.9] {
        let get = Expr::Call(
            Box::new(Expr::Field(Box::new(Expr::Ident("items".into())), "get".into())),
            vec![CallArgument::positional(Expr::Num(raw))],
        );
        let bracket = Expr::Index(Box::new(Expr::Ident("items".into())), Box::new(Expr::Num(raw)));
        let get_error = evaluate_expr(&get, &env).unwrap_err().to_string();
        let bracket_error = evaluate_expr(&bracket, &env).unwrap_err().to_string();
        assert_eq!(get_error, bracket_error);
    }
}

#[test]
fn string_and_list_predicate_methods_return_bool() {
    let mut env = Environment::new();
    env.set("text", Value::Str("hello".into()));
    env.set("items", Value::List(vec![Value::Num(2.0)].into()));
    for (receiver, method, arg) in [
        ("text", "contains", Expr::Str("ell".into())),
        ("text", "starts_with", Expr::Str("he".into())),
        ("text", "ends_with", Expr::Str("lo".into())),
        ("items", "contains", Expr::Num(2.0)),
    ] {
        let call = Expr::Call(
            Box::new(Expr::Field(Box::new(Expr::Ident(receiver.into())), method.into())),
            vec![CallArgument::positional(arg)],
        );
        assert_eq!(evaluate_expr(&call, &env).unwrap(), Value::Bool(true));
    }
}

#[test]
fn test_evaluate_method_string_split() {
    let mut env = Environment::new();
    env.set("text", Value::Str("a,b,c".to_string()));
    let expr = Expr::Call(
        Box::new(Expr::Field(Box::new(Expr::Ident("text".to_string())), "split".to_string())),
        vec![CallArgument::positional(Expr::Str(",".to_string()))],
    );

    let result = evaluate_expr(&expr, &env).unwrap();
    let list = result.as_list();
    assert_eq!(list.len(), 3);
    assert_eq!(list[0].as_str(), "a");
    assert_eq!(list[1].as_str(), "b");
    assert_eq!(list[2].as_str(), "c");
}

#[test]
fn list_length_is_a_property() {
    let mut env = Environment::new();
    env.set("items", Value::List(vec![Value::Num(1.0), Value::Num(2.0)].into()));
    let expr = Expr::Field(Box::new(Expr::Ident("items".into())), "length".into());

    let result = evaluate_expr(&expr, &env).unwrap();
    let call = Expr::Call(Box::new(expr), vec![]);
    assert!(
        evaluate_expr(&call, &env)
            .unwrap_err()
            .to_string()
            .contains("without parentheses")
    );
    assert_eq!(result.as_num(), 2.0);
}

#[test]
fn test_evaluate_method_list_get() {
    let mut env = Environment::new();
    env.set(
        "items",
        Value::List(vec![Value::Num(10.0), Value::Num(20.0), Value::Num(30.0)].into()),
    );
    let expr = Expr::Call(
        Box::new(Expr::Field(Box::new(Expr::Ident("items".to_string())), "get".to_string())),
        vec![CallArgument::positional(Expr::Num(2.0))],
    );

    let result = evaluate_expr(&expr, &env).unwrap();
    assert_eq!(result.as_num(), 30.0);
}

#[test]
fn test_evaluate_object_field_access() {
    let mut env = Environment::new();
    let mut fields = HashMap::new();
    fields.insert("x".to_string(), Value::Num(10.0));
    fields.insert("y".to_string(), Value::Num(20.0));
    env.set("point", Value::Object("Point".to_string(), fields.into()));

    let expr = Expr::Field(Box::new(Expr::Ident("point".to_string())), "x".to_string());

    let result = evaluate_expr(&expr, &env).unwrap();
    assert_eq!(result.as_num(), 10.0);
}

#[test]
fn object_fields_only_accept_parentheses_when_callable() {
    let mut env = Environment::with_base(std::sync::Arc::new(Default::default()));
    let mut fields = HashMap::new();
    fields.insert("x".into(), Value::Num(10.0));
    fields.insert(
        "compute".into(),
        Value::Closure(vec![], compiled_body(Expr::Num(20.)), CapturedEnv::default()),
    );
    env.set("point", Value::Object("Point".into(), fields.into()));

    let call = |name: &str| {
        Expr::Call(
            Box::new(Expr::Field(Box::new(Expr::Ident("point".into())), name.into())),
            vec![],
        )
    };
    assert!(
        evaluate_expr(&call("x"), &env)
            .unwrap_err()
            .to_string()
            .contains("without parentheses")
    );
    assert_eq!(evaluate_expr(&call("compute"), &env).unwrap().as_num(), 20.);
}

#[test]
fn test_evaluate_object_field_missing() {
    let mut env = Environment::new();
    let fields = HashMap::new();
    env.set("point", Value::Object("Point".to_string(), fields.into()));

    let expr = Expr::Field(Box::new(Expr::Ident("point".to_string())), "z".to_string());

    let result = evaluate_expr(&expr, &env);
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("z"));
}

#[test]
fn test_evaluate_method_num_abs() {
    let mut env = Environment::new();
    env.set("x", Value::Num(-42.5));
    let expr = Expr::Call(
        Box::new(Expr::Field(Box::new(Expr::Ident("x".to_string())), "abs".to_string())),
        vec![],
    );

    let result = evaluate_expr(&expr, &env).unwrap();
    assert_eq!(result.as_num(), 42.5);
}

#[test]
fn test_evaluate_method_unsupported() {
    let env = Environment::new();
    let expr = Expr::Call(
        Box::new(Expr::Field(Box::new(Expr::Ident("graph".to_string())), "plot".to_string())),
        vec![],
    );

    let result = evaluate_expr(&expr, &env);
    assert!(result.is_err());
}

#[test]
fn test_evaluate_index_on_list() {
    let mut env = Environment::new();
    env.set(
        "items",
        Value::List(vec![Value::Num(10.0), Value::Num(20.0), Value::Num(30.0)].into()),
    );
    let expr = Expr::Index(Box::new(Expr::Ident("items".to_string())), Box::new(Expr::Num(1.0)));

    let result = evaluate_expr(&expr, &env).unwrap();
    assert_eq!(result.as_num(), 20.0);
}

#[test]
fn test_evaluate_index_on_vec2() {
    let mut env = Environment::new();
    env.set("pos", Value::Vec2([100.0, 200.0]));
    let expr = Expr::Index(Box::new(Expr::Ident("pos".to_string())), Box::new(Expr::Num(0.0)));

    let result = evaluate_expr(&expr, &env).unwrap();
    assert_eq!(result.as_num(), 100.0);
}

#[test]
fn test_evaluate_index_on_string() {
    let mut env = Environment::new();
    env.set("text", Value::Str("hello".to_string()));
    let expr = Expr::Index(Box::new(Expr::Ident("text".to_string())), Box::new(Expr::Num(1.0)));

    let result = evaluate_expr(&expr, &env).unwrap();
    assert_eq!(result.as_str(), "e");
}

#[test]
fn test_evaluate_index_out_of_bounds() {
    let mut env = Environment::new();
    env.set("items", Value::List(vec![Value::Num(10.0)].into()));
    let expr = Expr::Index(Box::new(Expr::Ident("items".to_string())), Box::new(Expr::Num(5.0)));

    let result = evaluate_expr(&expr, &env);
    assert!(result.is_err());
}

#[test]
fn test_evaluate_construct_creates_object() {
    let env = Environment::new();
    let expr = Expr::Construct(
        "Point".to_string(),
        vec![
            crate::ast::Property::new("x", Expr::Num(10.0)),
            crate::ast::Property::new("y", Expr::Num(20.0)),
        ],
    );

    let result = evaluate_expr(&expr, &env).unwrap();
    match result {
        Value::Object(name, fields) => {
            assert_eq!(name, "Point");
            assert_eq!(fields.get("x").unwrap().as_num(), 10.0);
            assert_eq!(fields.get("y").unwrap().as_num(), 20.0);
        },
        other => panic!("Expected Object, got: {:?}", other),
    }
}

#[test]
fn test_evaluate_closure_captures_variable_at_creation_time() {
    // Use an env with a (empty) base to satisfy the stdlib-base invariant
    // checked by the debug_assert in evaluate_call.
    let mut env = Environment::with_base(std::sync::Arc::new(Default::default()));
    env.set("y", Value::Num(3.0));
    let closure = Value::Closure(
        vec!["x".to_string()],
        compiled_body(Expr::Binary(
            Box::new(Expr::Ident("x".to_string())),
            BinaryOp::Add,
            Box::new(Expr::Ident("y".to_string())),
        )),
        CapturedEnv(HashMap::from([("y".to_string(), Value::Num(3.0))]).into()),
    );
    env.set("f", closure);
    // y is changed in the environment after closure creation,
    // but the closure captured y=3 at creation time.
    env.set("y", Value::Num(10.0));

    let call_expr = Expr::call("f", vec![Expr::Num(4.0)]);
    let result = evaluate_expr(&call_expr, &env).expect("Evaluation failed");

    // With capture semantics, y=3 (captured at creation time)
    assert_eq!(result, Value::Num(7.0));
}

#[test]
fn test_evaluate_path_uses_flat_dotted_lookup_key() {
    // Direct dotted lookup must still work for injected sub-keys (backward compatibility).
    let mut env = Environment::new();
    env.set("node.at.x", Value::Num(320.0));

    let expr = Expr::Path(vec!["node".to_string(), "at".to_string(), "x".to_string()]);
    let result = evaluate_expr(&expr, &env).expect("path lookup should succeed");

    assert_eq!(result, Value::Num(320.0));
}

#[test]
fn test_time_to_ms() {
    assert_eq!(time_to_ms(&Time::Seconds(2.5)).unwrap(), 2500.0);
    assert_eq!(time_to_ms(&Time::Milliseconds(500)).unwrap(), 500.0);
}

#[test]
fn test_parse_color() {
    assert_eq!(parse_color(&Expr::Ident("red".to_string())), [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(parse_color(&Expr::Ident("unknown".to_string())), [0.8, 0.8, 0.8, 1.0]);
    assert_eq!(parse_color(&Expr::Num(1.0)), [0.8, 0.8, 0.8, 1.0]);
}

#[test]
fn test_bool_truthiness_in_conditionals_and_logic() {
    let env = Environment::new();

    let cond_true = Expr::Conditional(
        Box::new(Expr::Bool(true)),
        Box::new(Expr::Num(1.0)),
        Box::new(Expr::Num(0.0)),
    );
    assert_eq!(evaluate_expr(&cond_true, &env).unwrap(), Value::Num(1.0));

    let cond_false = Expr::Conditional(
        Box::new(Expr::Bool(false)),
        Box::new(Expr::Num(1.0)),
        Box::new(Expr::Num(0.0)),
    );
    assert_eq!(evaluate_expr(&cond_false, &env).unwrap(), Value::Num(0.0));

    let not_true = Expr::Unary(crate::ast::UnaryOp::Not, Box::new(Expr::Bool(true)));
    assert_eq!(evaluate_expr(&not_true, &env).unwrap(), Value::Bool(false));

    let not_zero = Expr::Unary(crate::ast::UnaryOp::Not, Box::new(Expr::Num(0.0)));
    assert_eq!(evaluate_expr(&not_zero, &env).unwrap(), Value::Bool(true));

    let and_expr =
        Expr::Binary(Box::new(Expr::Bool(true)), BinaryOp::And, Box::new(Expr::Bool(false)));
    assert_eq!(evaluate_expr(&and_expr, &env).unwrap(), Value::Bool(false));

    let or_expr =
        Expr::Binary(Box::new(Expr::Bool(true)), BinaryOp::Or, Box::new(Expr::Bool(false)));
    assert_eq!(evaluate_expr(&or_expr, &env).unwrap(), Value::Bool(true));
}

#[test]
fn test_evaluate_expr_sin_cos() {
    let mut env = Environment::new();
    load_standard_library(&mut env);
    // sin(0) = 0
    let result =
        evaluate_expr(&Expr::call("sin", vec![Expr::Num(0.0)]), &env).unwrap_or(Value::Num(0.0));
    assert!({
        let v = result.as_num();
        v.abs() < 1e-10
    });

    // sin(PI/2) ≈ 1
    let result =
        evaluate_expr(&Expr::call("sin", vec![Expr::Num(std::f64::consts::FRAC_PI_2)]), &env)
            .unwrap_or(Value::Num(0.0));
    assert!((result.as_num() - 1.0).abs() < 1e-10);

    // cos(0) = 1
    let result =
        evaluate_expr(&Expr::call("cos", vec![Expr::Num(0.0)]), &env).unwrap_or(Value::Num(0.0));
    assert!((result.as_num() - 1.0).abs() < 1e-10);

    // cos(PI) ≈ -1
    let result = evaluate_expr(&Expr::call("cos", vec![Expr::Num(std::f64::consts::PI)]), &env)
        .unwrap_or(Value::Num(0.0));
    assert!((result.as_num() + 1.0).abs() < 1e-10);

    // sin nested: sin(PI/6) * 2
    let result = evaluate_expr(
        &Expr::Binary(
            Box::new(Expr::call("sin", vec![Expr::Num(std::f64::consts::FRAC_PI_6)])),
            BinaryOp::Mul,
            Box::new(Expr::Num(2.0)),
        ),
        &env,
    )
    .unwrap_or(Value::Num(0.0));
    assert!((result.as_num() - 1.0).abs() < 1e-10);
}

#[test]
fn test_evaluate_expr_format() {
    let mut env = Environment::new();
    load_standard_library(&mut env);
    // format("value: {}", 42)
    let result = evaluate_expr(
        &Expr::call("format", vec![Expr::Str("value: {}".to_string()), Expr::Num(42.0)]),
        &env,
    )
    .unwrap_or(Value::Num(0.0));
    assert_eq!(result.as_str(), "value: 42");

    // format("x={}, y={}", 10, 20)
    let result = evaluate_expr(
        &Expr::call(
            "format",
            vec![
                Expr::Str("x={}, y={}".to_string()),
                Expr::Num(10.0),
                Expr::Num(20.0),
            ],
        ),
        &env,
    )
    .unwrap_or(Value::Num(0.0));
    assert_eq!(result.as_str(), "x=10, y=20");

    // format with no args
    let result = evaluate_expr(&Expr::call("format", vec![]), &env).unwrap_or(Value::Num(0.0));
    assert_eq!(result.as_str(), "");

    // format with text and sin
    let result = evaluate_expr(
        &Expr::call(
            "format",
            vec![
                Expr::Str("sin(π/2) = {}".to_string()),
                Expr::call("sin", vec![Expr::Num(std::f64::consts::FRAC_PI_2)]),
            ],
        ),
        &env,
    )
    .unwrap_or(Value::Num(0.0));
    assert_eq!(result.as_str(), "sin(π/2) = 1");
}

#[test]
fn test_evaluate_expr_path_uses_dotted_environment_lookup() {
    let mut env = Environment::new();
    env.set("left.badge.color", Value::Num(7.0));

    let result = evaluate_expr(
        &Expr::Path(vec!["left".to_string(), "badge".to_string(), "color".to_string()]),
        &env,
    )
    .expect("path lookup should resolve from dotted environment key");

    assert_eq!(result.as_num(), 7.0);
}

#[test]
fn test_evaluate_expr_constants() {
    let mut env = Environment::new();
    load_standard_library(&mut env);
    assert!(
        (evaluate_expr(&Expr::Ident("PI".to_string()), &env)
            .unwrap_or(Value::Num(0.0))
            .as_num()
            - std::f64::consts::PI)
            .abs()
            < 1e-10
    );
    assert!(
        (evaluate_expr(&Expr::Ident("TAU".to_string()), &env)
            .unwrap_or(Value::Num(0.0))
            .as_num()
            - std::f64::consts::TAU)
            .abs()
            < 1e-10
    );
}

#[test]
fn test_evaluate_expr_tuple() {
    let mut env = Environment::new();
    load_standard_library(&mut env);
    let result = evaluate_expr(&Expr::Tuple(vec![Expr::Num(100.0), Expr::Num(200.0)]), &env)
        .unwrap_or(Value::Num(0.0));
    assert_eq!(result.as_vec2(), [100.0, 200.0]);

    // Tuple with call expressions
    let result = evaluate_expr(
        &Expr::Tuple(vec![
            Expr::call("sin", vec![Expr::Num(0.0)]),
            Expr::call("cos", vec![Expr::Num(0.0)]),
        ]),
        &env,
    )
    .unwrap_or(Value::Num(0.0));
    assert_eq!(result.as_vec2(), [0.0, 1.0]);
}

#[test]
fn test_evaluate_expr_modulo() {
    let mut env = Environment::new();
    load_standard_library(&mut env);

    // Basic modulo: 10 % 3 = 1
    let result = evaluate_expr(
        &Expr::Binary(Box::new(Expr::Num(10.0)), BinaryOp::Mod, Box::new(Expr::Num(3.0))),
        &env,
    )
    .unwrap_or(Value::Num(0.0));
    assert!((result.as_num() - 1.0).abs() < 1e-10);

    // Modulo with division: 7 % 2 = 1
    let result = evaluate_expr(
        &Expr::Binary(Box::new(Expr::Num(7.0)), BinaryOp::Mod, Box::new(Expr::Num(2.0))),
        &env,
    )
    .unwrap_or(Value::Num(0.0));
    assert!((result.as_num() - 1.0).abs() < 1e-10);

    // Modulo with sin result: sin(PI/2) % 2 = 1 % 2 = 1
    let result = evaluate_expr(
        &Expr::Binary(
            Box::new(Expr::call("sin", vec![Expr::Num(std::f64::consts::FRAC_PI_2)])),
            BinaryOp::Mod,
            Box::new(Expr::Num(2.0)),
        ),
        &env,
    )
    .unwrap_or(Value::Num(0.0));
    assert!((result.as_num() - 1.0).abs() < 1e-10);

    // Nested modulo: (10 % 3) % 2 = 1 % 2 = 1
    let result = evaluate_expr(
        &Expr::Binary(
            Box::new(Expr::Binary(
                Box::new(Expr::Num(10.0)),
                BinaryOp::Mod,
                Box::new(Expr::Num(3.0)),
            )),
            BinaryOp::Mod,
            Box::new(Expr::Num(2.0)),
        ),
        &env,
    )
    .unwrap_or(Value::Num(0.0));
    assert!((result.as_num() - 1.0).abs() < 1e-10);
}

#[test]
fn test_evaluate_expr_vec2_operations() {
    let mut env = Environment::new();
    load_standard_library(&mut env);

    // Vec2 addition: (10, 20) + (5, 5) = (15, 25)
    let result = evaluate_expr(
        &Expr::Binary(
            Box::new(Expr::Tuple(vec![Expr::Num(10.0), Expr::Num(20.0)])),
            BinaryOp::Add,
            Box::new(Expr::Tuple(vec![Expr::Num(5.0), Expr::Num(5.0)])),
        ),
        &env,
    )
    .unwrap_or(Value::Num(0.0));
    assert_eq!(result.as_vec2(), [15.0, 25.0]);

    // Vec2 subtraction: (10, 20) - (3, 8) = (7, 12)
    let result = evaluate_expr(
        &Expr::Binary(
            Box::new(Expr::Tuple(vec![Expr::Num(10.0), Expr::Num(20.0)])),
            BinaryOp::Sub,
            Box::new(Expr::Tuple(vec![Expr::Num(3.0), Expr::Num(8.0)])),
        ),
        &env,
    )
    .unwrap_or(Value::Num(0.0));
    assert_eq!(result.as_vec2(), [7.0, 12.0]);

    // Vec2 multiplication: (10, 20) * (2, 3) = (20, 60)
    let result = evaluate_expr(
        &Expr::Binary(
            Box::new(Expr::Tuple(vec![Expr::Num(10.0), Expr::Num(20.0)])),
            BinaryOp::Mul,
            Box::new(Expr::Tuple(vec![Expr::Num(2.0), Expr::Num(3.0)])),
        ),
        &env,
    )
    .unwrap_or(Value::Num(0.0));
    assert_eq!(result.as_vec2(), [20.0, 60.0]);

    // Vec2 division: (10, 20) / (2, 4) = (5, 5)
    let result = evaluate_expr(
        &Expr::Binary(
            Box::new(Expr::Tuple(vec![Expr::Num(10.0), Expr::Num(20.0)])),
            BinaryOp::Div,
            Box::new(Expr::Tuple(vec![Expr::Num(2.0), Expr::Num(4.0)])),
        ),
        &env,
    )
    .unwrap_or(Value::Num(0.0));
    assert_eq!(result.as_vec2(), [5.0, 5.0]);

    // Vec2 modulo: (10, 21) % (3, 4) = (1, 1)
    let result = evaluate_expr(
        &Expr::Binary(
            Box::new(Expr::Tuple(vec![Expr::Num(10.0), Expr::Num(21.0)])),
            BinaryOp::Mod,
            Box::new(Expr::Tuple(vec![Expr::Num(3.0), Expr::Num(4.0)])),
        ),
        &env,
    )
    .unwrap_or(Value::Num(0.0));
    assert_eq!(result.as_vec2(), [1.0, 1.0]);

    // Scalar-Vec2 multiplication: 2 * (10, 20) = (20, 40)
    let result = evaluate_expr(
        &Expr::Binary(
            Box::new(Expr::Num(2.0)),
            BinaryOp::Mul,
            Box::new(Expr::Tuple(vec![Expr::Num(10.0), Expr::Num(20.0)])),
        ),
        &env,
    )
    .unwrap_or(Value::Num(0.0));
    assert_eq!(result.as_vec2(), [20.0, 40.0]);

    // Vec2 with sin/cos: (sin(0), cos(0)) = (0, 1)
    let result = evaluate_expr(
        &Expr::Tuple(vec![
            Expr::call("sin", vec![Expr::Num(0.0)]),
            Expr::call("cos", vec![Expr::Num(0.0)]),
        ]),
        &env,
    )
    .unwrap_or(Value::Num(0.0));
    assert_eq!(result.as_vec2(), [0.0, 1.0]);
}

#[test]
fn test_evaluate_expr_vec3_operations() {
    let mut env = Environment::new();
    load_standard_library(&mut env);

    // Vec3 addition: (1, 2, 3) + (4, 5, 6) = (5, 7, 9)
    let result = evaluate_expr(
        &Expr::Binary(
            Box::new(Expr::Tuple(vec![Expr::Num(1.0), Expr::Num(2.0), Expr::Num(3.0)])),
            BinaryOp::Add,
            Box::new(Expr::Tuple(vec![Expr::Num(4.0), Expr::Num(5.0), Expr::Num(6.0)])),
        ),
        &env,
    )
    .unwrap_or(Value::Num(0.0));
    assert_eq!(result.as_vec3(), [5.0, 7.0, 9.0]);

    // Vec3 scalar multiplication: 2 * (1, 2, 3) = (2, 4, 6)
    let result = evaluate_expr(
        &Expr::Binary(
            Box::new(Expr::Num(2.0)),
            BinaryOp::Mul,
            Box::new(Expr::Tuple(vec![Expr::Num(1.0), Expr::Num(2.0), Expr::Num(3.0)])),
        ),
        &env,
    )
    .unwrap_or(Value::Num(0.0));
    assert_eq!(result.as_vec3(), [2.0, 4.0, 6.0]);
}

#[test]
fn test_evaluate_expr_color_operations() {
    let mut env = Environment::new();
    load_standard_library(&mut env);

    // Color addition: RED + GREEN = (1, 1, 0, 2)
    let result = evaluate_expr(
        &Expr::Binary(
            Box::new(Expr::Ident("RED".to_string())),
            BinaryOp::Add,
            Box::new(Expr::Ident("GREEN".to_string())),
        ),
        &env,
    )
    .unwrap_or(Value::Num(0.0));
    let color = result.as_color();
    assert!((color[0] - 1.0).abs() < 1e-10);
    assert!((color[1] - 1.0).abs() < 1e-10);
    assert!((color[2] - 0.0).abs() < 1e-10);
    assert!((color[3] - 2.0).abs() < 1e-10);

    // Color scalar multiplication: 0.5 * BLUE = (0, 0, 0.5, 0.5)
    let result = evaluate_expr(
        &Expr::Binary(
            Box::new(Expr::Num(0.5)),
            BinaryOp::Mul,
            Box::new(Expr::Ident("BLUE".to_string())),
        ),
        &env,
    )
    .unwrap_or(Value::Num(0.0));
    let color = result.as_color();
    assert!((color[0] - 0.0).abs() < 1e-10);
    assert!((color[1] - 0.0).abs() < 1e-10);
    assert!((color[2] - 0.5).abs() < 1e-10);
    assert!((color[3] - 0.5).abs() < 1e-10);

    // Color subtraction: WHITE - RED = (0, 1, 1, 0) - alpha fades out
    let result = evaluate_expr(
        &Expr::Binary(
            Box::new(Expr::Ident("WHITE".to_string())),
            BinaryOp::Sub,
            Box::new(Expr::Ident("RED".to_string())),
        ),
        &env,
    )
    .unwrap_or(Value::Num(0.0));
    let color = result.as_color();
    assert!((color[0] - 0.0).abs() < 1e-10);
    assert!((color[1] - 1.0).abs() < 1e-10);
    assert!((color[2] - 1.0).abs() < 1e-10);
}

#[test]
fn test_evaluate_expr_rand() {
    let mut env = Environment::new();
    load_standard_library(&mut env);

    // rand() should return a value between 0 and 1
    let result = evaluate_expr(&Expr::call("rand", vec![]), &env).unwrap_or(Value::Num(0.0));
    let val = result.as_num();
    assert!((0.0..1.0).contains(&val), "rand() should return value in [0, 1), got {}", val);

    // rand() with expressions: rand() * 100 should be in [0, 100)
    let result = evaluate_expr(
        &Expr::Binary(
            Box::new(Expr::call("rand", vec![])),
            BinaryOp::Mul,
            Box::new(Expr::Num(100.0)),
        ),
        &env,
    )
    .unwrap_or(Value::Num(0.0));
    let val = result.as_num();
    assert!((0.0..100.0).contains(&val), "rand() * 100 should be in [0, 100), got {}", val);
}

#[test]
fn seeded_rand_is_deterministic() {
    let source = r#"
        c: Ellipse, radius: 50, color: red
        always {
            c.position = (seeded_rand(1.0) * 100, seeded_rand(2.0) * 100)
        }
    "#;
    let ast = animatix_syntax::parser::parse_source(source).0.unwrap();
    let timeline = super::super::Timeline::build(&ast);
    let track = timeline.world.tracks.get_id("c").unwrap();
    let pos1 = timeline.world.geometry(track).position.get(0, [0.0, 0.0]);

    // Rebuild and re-evaluate — same seed must produce same value
    let timeline2 = super::super::Timeline::build(&ast);
    let track2 = timeline2.world.tracks.get_id("c").unwrap();
    let pos2 = timeline2.world.geometry(track2).position.get(0, [0.0, 0.0]);
    assert_eq!(pos1, pos2, "seeded_rand must be deterministic for the same seed");
}

#[test]
fn seeded_rand_returns_value_in_range() {
    let source = r#"
        c: Ellipse, radius: 50, color: red
        always {
            c.position = (seeded_rand(42.0) * 100, seeded_rand(42.0) * 100)
        }
    "#;
    let ast = animatix_syntax::parser::parse_source(source).0.unwrap();
    let timeline = super::super::Timeline::build(&ast);
    let track = timeline.world.tracks.get_id("c").unwrap();
    let pos = timeline.world.geometry(track).position.get(0, [0.0, 0.0]);
    assert!(
        pos[0] >= 0.0 && pos[0] <= 100.0,
        "seeded_rand should return value in [0,1] range, got {}",
        pos[0]
    );
    assert!(
        pos[1] >= 0.0 && pos[1] <= 100.0,
        "seeded_rand should return value in [0,1] range, got {}",
        pos[1]
    );
}

#[test]
fn seeded_rand_different_seeds_produce_different_values() {
    let source = r#"
        c: Ellipse, radius: 50, color: red
    "#;
    let ast = animatix_syntax::parser::parse_source(source).0.unwrap();
    let timeline = super::super::Timeline::build(&ast);

    // Evaluate seeded_rand with different seeds directly in the timeline's env
    let expr1 = Expr::call("seeded_rand", vec![Expr::Num(1.0)]);
    let expr2 = Expr::call("seeded_rand", vec![Expr::Num(2.0)]);

    let val1 = evaluate_expr(&expr1, &timeline.env).unwrap();
    let val2 = evaluate_expr(&expr2, &timeline.env).unwrap();

    let n1 = match val1 {
        Value::Num(n) => n,
        _ => panic!("expected num"),
    };
    let n2 = match val2 {
        Value::Num(n) => n,
        _ => panic!("expected num"),
    };

    assert_ne!(n1, n2, "different seeds should produce different values");
}

#[test]
fn test_object_field_read_via_path_walk() {
    // Directly set up an Object in the env and read a field via path walk
    let mut env = Environment::new();
    let mut fields = std::collections::HashMap::new();
    fields.insert("x".to_string(), Value::Num(10.0));
    fields.insert("y".to_string(), Value::Num(20.0));
    env.set("p", Value::Object("Point".to_string(), fields.into()));

    // Read p.x via path walk (no dotted sub-key in env)
    let expr = Expr::Path(vec!["p".to_string(), "x".to_string()]);
    let result = evaluate_expr(&expr, &env).expect("path walk should succeed");
    assert_eq!(result, Value::Num(10.0));

    // Read p.y
    let expr = Expr::Path(vec!["p".to_string(), "y".to_string()]);
    let result = evaluate_expr(&expr, &env).expect("path walk should succeed");
    assert_eq!(result, Value::Num(20.0));
}

#[test]
fn test_object_field_read_nonexistent_field() {
    let mut env = Environment::new();
    let mut fields = std::collections::HashMap::new();
    fields.insert("x".to_string(), Value::Num(10.0));
    env.set("p", Value::Object("Point".to_string(), fields.into()));

    // Read p.z — field doesn't exist
    let expr = Expr::Path(vec!["p".to_string(), "z".to_string()]);
    let result = evaluate_expr(&expr, &env);
    assert!(result.is_err(), "expected error for nonexistent field");
    if let Err(EvalError::UndefinedVariable(path)) = result {
        assert_eq!(path, "p.z", "error should reference full path");
    } else {
        panic!("expected UndefinedVariable error");
    }
}

#[test]
fn test_object_field_read_non_object_intermediate() {
    let mut env = Environment::new();
    env.set("x", Value::Num(42.0));

    // x.y — x is a number, not an object
    let expr = Expr::Path(vec!["x".to_string(), "y".to_string()]);
    let result = evaluate_expr(&expr, &env);
    assert!(result.is_err(), "expected error for non-object intermediate");
}

#[test]
fn test_construct_different_properties_different_hash() {
    let construct_a = Expr::Construct(
        "Button".to_string(),
        vec![crate::ast::Property::new(
            "text",
            Expr::Str("A".to_string()),
        )],
    );
    let construct_b = Expr::Construct(
        "Button".to_string(),
        vec![crate::ast::Property::new(
            "text",
            Expr::Str("B".to_string()),
        )],
    );
    let construct_c = Expr::Construct(
        "Button".to_string(),
        vec![crate::ast::Property::new(
            "label",
            Expr::Str("A".to_string()),
        )],
    );
    let hash_a = super::expr::expr_hash(&construct_a).expect("construct should be cacheable");
    let hash_b = super::expr::expr_hash(&construct_b).expect("construct should be cacheable");
    let hash_c = super::expr::expr_hash(&construct_c).expect("construct should be cacheable");

    assert_ne!(hash_a, hash_b, "different property values must produce different hashes");
    assert_ne!(hash_a, hash_c, "different property names must produce different hashes");
}

#[test]
fn test_match_different_patterns_different_hash() {
    use crate::ast::MatchPattern;

    let match_1 = Expr::Match(
        Box::new(Expr::Ident("x".to_string())),
        vec![
            (MatchPattern::Num(1.0), Box::new(Expr::Str("yes".to_string()))),
            (MatchPattern::Wildcard, Box::new(Expr::Str("no".to_string()))),
        ],
    );
    let match_2 = Expr::Match(
        Box::new(Expr::Ident("x".to_string())),
        vec![
            (MatchPattern::Num(2.0), Box::new(Expr::Str("yes".to_string()))),
            (MatchPattern::Wildcard, Box::new(Expr::Str("no".to_string()))),
        ],
    );
    let match_str = Expr::Match(
        Box::new(Expr::Ident("x".to_string())),
        vec![
            (MatchPattern::Str("alpha".to_string()), Box::new(Expr::Str("yes".to_string()))),
            (MatchPattern::Wildcard, Box::new(Expr::Str("no".to_string()))),
        ],
    );
    let match_range = Expr::Match(
        Box::new(Expr::Ident("x".to_string())),
        vec![
            (
                MatchPattern::Range(
                    Box::new(MatchPattern::Num(1.0)),
                    Box::new(MatchPattern::Num(5.0)),
                ),
                Box::new(Expr::Str("yes".to_string())),
            ),
            (MatchPattern::Wildcard, Box::new(Expr::Str("no".to_string()))),
        ],
    );

    let h1 = super::expr::expr_hash(&match_1).expect("match should be cacheable");
    let h2 = super::expr::expr_hash(&match_2).expect("match should be cacheable");
    let h_str = super::expr::expr_hash(&match_str).expect("match should be cacheable");
    let h_range = super::expr::expr_hash(&match_range).expect("match should be cacheable");

    assert_ne!(h1, h2, "different numeric pattern values must produce different hashes");
    assert_ne!(h1, h_str, "num pattern vs str pattern must produce different hashes");
    assert_ne!(h1, h_range, "num pattern vs range pattern must produce different hashes");
}

#[test]
fn test_evaluate_expr_no_false_collision_construct_and_match() {
    clear_eval_cache();
    let env = Environment::new();

    // 1. Construct evaluation test
    let construct_a = Expr::Construct(
        "Button".to_string(),
        vec![crate::ast::Property::new(
            "text",
            Expr::Str("A".to_string()),
        )],
    );
    let construct_b = Expr::Construct(
        "Button".to_string(),
        vec![crate::ast::Property::new(
            "text",
            Expr::Str("B".to_string()),
        )],
    );

    let res_a = evaluate_expr(&construct_a, &env).expect("eval construct_a should succeed");
    let res_b = evaluate_expr(&construct_b, &env).expect("eval construct_b should succeed");

    match (&res_a, &res_b) {
        (Value::Object(_, fields_a), Value::Object(_, fields_b)) => {
            assert_eq!(fields_a.get("text").unwrap().as_str(), "A");
            assert_eq!(fields_b.get("text").unwrap().as_str(), "B");
        },
        _ => panic!("expected object values"),
    }

    // 2. Match evaluation test
    use crate::ast::MatchPattern;
    let mut match_env = Environment::new();
    match_env.set("x", Value::Num(1.0));

    let match_arm_1 = Expr::Match(
        Box::new(Expr::Ident("x".to_string())),
        vec![
            (MatchPattern::Num(1.0), Box::new(Expr::Str("hit".to_string()))),
            (MatchPattern::Wildcard, Box::new(Expr::Str("miss".to_string()))),
        ],
    );
    let match_arm_2 = Expr::Match(
        Box::new(Expr::Ident("x".to_string())),
        vec![
            (MatchPattern::Num(2.0), Box::new(Expr::Str("hit".to_string()))),
            (MatchPattern::Wildcard, Box::new(Expr::Str("miss".to_string()))),
        ],
    );

    let val1 = evaluate_expr(&match_arm_1, &match_env).expect("match 1 should evaluate");
    let val2 = evaluate_expr(&match_arm_2, &match_env).expect("match 2 should evaluate");

    assert_eq!(val1.as_str(), "hit");
    assert_eq!(val2.as_str(), "miss");
}

#[test]
fn test_compiled_expr_cache_works_and_cleared() {
    clear_eval_cache();
    assert_eq!(super::expr::compiled_expr_cache_len(), 0);
    assert_eq!(super::expr::eval_cache_len(), 0);

    let mut env = Environment::new();
    env.set("a", Value::Num(10.0));

    // A non-trivial expression: a * 2 + 1
    let expr = Expr::Binary(
        Box::new(Expr::Binary(
            Box::new(Expr::Ident("a".to_string())),
            BinaryOp::Mul,
            Box::new(Expr::Num(2.0)),
        )),
        BinaryOp::Add,
        Box::new(Expr::Num(1.0)),
    );

    // Initial evaluation should compile and populate both caches
    let val1 = evaluate_expr(&expr, &env).expect("eval should succeed");
    assert_eq!(val1.as_num(), 21.0);
    assert_eq!(super::expr::compiled_expr_cache_len(), 1);
    assert_eq!(super::expr::eval_cache_len(), 1);

    // Mutating the environment invalidates EVAL_CACHE on lookup, but COMPILED_EXPR_CACHE should hit
    env.set("a", Value::Num(20.0));
    let val2 = evaluate_expr(&expr, &env).expect("eval with new env should succeed");
    assert_eq!(val2.as_num(), 41.0);
    assert_eq!(
        super::expr::compiled_expr_cache_len(),
        1,
        "compiled expr should be reused from cache"
    );

    // Calling clear_eval_cache() should empty both caches
    clear_eval_cache();
    assert_eq!(super::expr::compiled_expr_cache_len(), 0);
    assert_eq!(super::expr::eval_cache_len(), 0);

    // Evaluating again compiles anew and caches
    let val3 = evaluate_expr(&expr, &env).expect("eval after clear should succeed");
    assert_eq!(val3.as_num(), 41.0);
    assert_eq!(super::expr::compiled_expr_cache_len(), 1);
    assert_eq!(super::expr::eval_cache_len(), 1);
}

#[test]
fn plan_expressions_bypass_expression_and_compiled_caches() {
    use crate::ast::PlanBody;
    use crate::timeline::plan_value::PlanOp;

    clear_eval_cache();
    let env = Environment::new();
    let timeline_expr = Expr::Timeline(PlanBody::new(Vec::new()));
    let sequence_expr = Expr::Sequence(PlanBody::new(Vec::new()));

    assert_eq!(super::expr::expr_hash(&timeline_expr), None);
    assert_eq!(super::expr::expr_hash(&sequence_expr), None);
    assert_eq!(
        super::expr::expr_hash(&Expr::Stagger {
            modifiers: Vec::new(),
            plan: PlanBody::new(Vec::new()),
        }),
        None
    );
    assert_eq!(super::expr::expr_hash(&Expr::List(vec![timeline_expr.clone()])), None);
    assert_eq!(
        super::expr::expr_hash(&Expr::call("identity", vec![timeline_expr.clone()])),
        None
    );
    assert_eq!(
        super::expr::expr_hash(&Expr::Closure(Vec::new(), Box::new(timeline_expr.clone()))),
        None
    );

    // Under the old Debug hash, these two expressions had the same tag and
    // identical body text, so the second evaluation could reuse the first
    // expression's cached timeline plan.
    let Value::TimelinePlan(timeline) =
        evaluate_expr(&timeline_expr, &env).expect("timeline plan should evaluate")
    else {
        panic!("expected a timeline plan");
    };
    let Value::TimelinePlan(sequence) =
        evaluate_expr(&sequence_expr, &env).expect("sequence plan should evaluate")
    else {
        panic!("expected a sequence plan");
    };
    assert_ne!(timeline.ops(), sequence.ops());
    assert!(matches!(
        &sequence.ops()[0],
        PlanOp::Statements(statements)
            if matches!(statements.first(), Some(crate::ast::Stmt::Sequence { .. }))
    ));

    let Value::TimelinePlan(repeated) =
        evaluate_expr(&timeline_expr, &env).expect("repeated timeline should evaluate")
    else {
        panic!("expected a repeated timeline plan");
    };
    assert_ne!(timeline.id(), repeated.id(), "plan evaluation must capture afresh");
    assert_eq!(super::expr::eval_cache_len(), 0);
    assert_eq!(super::expr::compiled_expr_cache_len(), 0);
}

#[test]
fn expr_hash_tags_distinguish_closures_and_conditionals() {
    let closure = Expr::Closure(Vec::new(), Box::new(Expr::Num(1.0)));
    let conditional = Expr::Conditional(
        Box::new(Expr::Bool(true)),
        Box::new(Expr::Num(1.0)),
        Box::new(Expr::Num(0.0)),
    );
    let closure_hash = super::expr::expr_hash(&closure).expect("closure should be cacheable");
    let conditional_hash =
        super::expr::expr_hash(&conditional).expect("conditional should be cacheable");

    assert_ne!(closure_hash, conditional_hash);
}
